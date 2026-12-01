# frozen_string_literal: true

require 'json'
require 'open3'
require 'tempfile'
require 'fileutils'
require_relative 'visualci/version'

# VisualCI client: queue snapshots during a test run, upload them in one go at the end.
#
#   VisualCI.snapshot('invoice_typical', 'spec/artifacts/invoice_typical.pdf', engine: 'pdfbox')
#
# At exit (or when VisualCI.flush is called) the queued snapshots are uploaded with `visualci upload --manifest`
# and this process's shard is finalized. Enabled when VISUALCI_TOKEN is set. The build comes from
# VISUALCI_BUILD_ID (a CI step creates it with `visualci build create --shards N` and exports it); without one, a
# local build is created on first use, so laptops compare against the baseline too.
module VisualCI
  class Error < StandardError; end

  # Raised at the end of a test (or at the first change with VISUALCI_FAIL_FAST) in a local run, listing every
  # snapshot the test changed.
  class Changed < StandardError; end

  Snapshot = Struct.new(:name, :path, :platform, :threshold, :engine, :format, :ignore, keyword_init: true)
  FORMATS = %w[text json html].freeze

  class << self
    attr_writer :cli

    def cli
      @cli ||= ENV.fetch('VISUALCI_CLI', 'visualci')
    end

    def enabled?
      !ENV['VISUALCI_TOKEN'].to_s.empty? && ENV['VISUALCI_DISABLED'].to_s.empty?
    end

    # Queue a file (a PDF, PNG, JPEG, WebP or text file). The file is copied, so tests may delete theirs.
    def snapshot(name, path, platform: '', threshold: nil, engine: nil)
      return false unless enabled?
      raise Error, "#{path} does not exist" unless File.exist?(path)

      mutex.synchronize do
        copy = File.join(staging_dir, "#{queue.size}-#{File.basename(path)}")
        FileUtils.cp(path, copy)
        queue << Snapshot.new(name: name.to_s, path: copy, platform: platform.to_s, threshold: threshold, engine: engine)
      end
      true
    end

    # Queue a value as a text snapshot: a String as it is, anything else as JSON (a Hash or Array from an API
    # response, a serialized component tree). `format:` is `text`, `json` or `html`; JSON is compared with its keys
    # sorted and HTML with its attributes sorted, so only real changes count.
    #
    # `ignore:` lists values that change on every run, for this snapshot only: JSON paths (strings starting with `$`,
    # such as `$.generated_at` or `$.items[*].id`) and regular expressions (Regexp objects or other strings). It also
    # takes a Hash with `json_paths:` and `text_patterns:`. Matches are replaced with `[ignored]` before comparing.
    def text_snapshot(name, value, format: nil, platform: '', ignore: nil)
      return false unless enabled?

      format = (format || (value.is_a?(String) ? 'text' : 'json')).to_s
      raise Error, "format must be one of #{FORMATS.join(', ')}" unless FORMATS.include?(format)

      ignore = ignore_rules(ignore)

      content = value.is_a?(String) ? value : JSON.pretty_generate(value)
      mutex.synchronize do
        copy = File.join(staging_dir, "#{queue.size}-text.#{format == 'text' ? 'txt' : format}")
        File.write(copy, content)
        queue << Snapshot.new(name: name.to_s, path: copy, platform: platform.to_s, format: format, ignore: ignore)
      end
      true
    end

    # Upload the queued snapshots and finalize this shard. Returns the build id, or nil when nothing was sent.
    def flush
      upload_queued
      return nil unless @uploaded

      build = build_id
      finalize_args = [cli, 'build', 'finalize', '--build', build]
      finalize_args += ['--shard', shard_index.to_s] if shard_index
      run!(*finalize_args)
      build
    end

    # A local run (no VISUALCI_BUILD_ID from CI): each test's snapshots are compared as it ends.
    def local?
      ENV['VISUALCI_BUILD_ID'].to_s.empty?
    end

    # Upload the snapshots queued so far, compare them now, and return a line for each one that changed or is new
    # ("invoice_typical (local-mac) changed: https://…"). Empty when nothing changed, nothing was queued, or this
    # isn't a local run.
    def check_queued
      return [] unless enabled? && local?

      sent = upload_queued
      return [] if sent.empty?

      sent.group_by(&:platform).flat_map do |platform, list|
        cmd = [cli, 'compare', '--wait', '--build', build_id, '--platform', platform.to_s, *list.map(&:name)]
        out, err, status = Open3.capture3(*cmd)
        warn(err) unless err.strip.empty?
        case status.exitstatus
        when 0 then []
        when 1 then out.lines.map(&:strip).reject(&:empty?)
        when 3
          warn('visualci: some snapshots were still rendering; the build will compare them when it finishes')
          []
        else raise Error, "visualci compare failed: #{err.strip}"
        end
      end
    end

    # Raise VisualCI::Changed listing every changed snapshot (for an RSpec `after` hook).
    def check_queued!
      failures = check_queued
      return if failures.empty?

      count = failures.size == 1 ? '1 snapshot' : "#{failures.size} snapshots"
      raise Changed, "VisualCI: #{count} changed in this test. Approve on VisualCI if the change is right:\n" \
                     "#{failures.map { |f| "  #{f}" }.join("\n")}"
    end

    # Fail at the first changed snapshot, as the test runner normally would, instead of at the end of the test.
    def fail_fast?
      !ENV['VISUALCI_FAIL_FAST'].to_s.empty?
    end

    # `{json_paths:, text_patterns:}` from an Array or Hash of rules, or nil for none.
    def ignore_rules(rules)
      return nil if rules.nil? || (rules.respond_to?(:empty?) && rules.empty?)

      if rules.is_a?(Hash)
        rules = rules.transform_keys(&:to_s)
        unknown = rules.keys - %w[json_paths text_patterns]
        raise Error, "ignore: unknown keys #{unknown.join(', ')}" unless unknown.empty?

        paths = Array(rules['json_paths']).map(&:to_s)
        patterns = Array(rules['text_patterns']).map { |p| p.is_a?(Regexp) ? p.source : p.to_s }
      else
        paths, patterns = Array(rules).partition { |r| r.is_a?(String) && r.start_with?('$') }
        patterns = patterns.map { |p| p.is_a?(Regexp) ? p.source : p.to_s }
      end
      { 'json_paths' => paths, 'text_patterns' => patterns }
    end

    def build_id
      @build_id ||= ENV['VISUALCI_BUILD_ID'].to_s.empty? ? create_local_build : ENV.fetch('VISUALCI_BUILD_ID')
    end

    def reset!
      @queue = []
      @build_id = nil
      @uploaded = false
    end

    private

    def mutex
      @mutex ||= Mutex.new
    end

    def queue
      @queue ||= []
    end

    def staging_dir
      @staging_dir ||= Dir.mktmpdir('visualci')
    end

    def shard_index
      index = ENV['VISUALCI_SHARD'] || ENV.fetch('CIRCLE_NODE_INDEX', nil)
      index&.to_i
    end

    # Upload the queued snapshots to the build and return them.
    def upload_queued
      snapshots = mutex.synchronize { queue.dup }
      return [] if snapshots.empty?

      manifest = Tempfile.new(['visualci-manifest', '.json'])
      manifest.write(JSON.generate(snapshots.map { |s| s.to_h.compact }))
      manifest.close
      run!(cli, 'upload', '--manifest', manifest.path, '--build', build_id)
      # Only what was uploaded leaves the queue, so a failed upload is tried again at exit.
      mutex.synchronize { queue.shift(snapshots.size) }
      @uploaded = true
      snapshots
    ensure
      manifest&.unlink
    end

    def create_local_build
      out = run!(cli, 'build', 'create', '--mode', 'local', '--subset')
      out.strip.lines.last.to_s.strip
    end

    def run!(*cmd)
      out, err, status = Open3.capture3(*cmd)
      raise Error, "#{cmd.first(3).join(' ')} failed: #{err.strip}" unless status.success?

      warn(err) unless err.strip.empty?
      out
    end
  end
end

at_exit { VisualCI.flush if VisualCI.enabled? }
