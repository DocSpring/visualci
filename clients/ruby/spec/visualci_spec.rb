# frozen_string_literal: true

require 'minitest/autorun'
require 'tmpdir'
require_relative '../lib/visualci'

# Runs against a fake CLI that records its arguments.
class VisualCITest < Minitest::Test
  def setup
    @dir = Dir.mktmpdir
    @log = File.join(@dir, 'calls.log')
    @cli = File.join(@dir, 'visualci')
    File.write(@cli, <<~SH)
      #!/bin/sh
      echo "$@" >> #{@log}
      case "$1 $2" in
        "build create") echo build-123 ;;
        "upload --manifest") cp "$3" #{@dir}/manifest.json ;;
        "compare --wait")
          shift 6
          status=0
          for name in "$@"; do
            case "$name" in *changed*) echo "$name (local-mac) changed: https://app.visualci.com/x"; status=1 ;; esac
          done
          exit $status ;;
      esac
    SH
    File.chmod(0o755, @cli)
    ENV['VISUALCI_TOKEN'] = 'vci_test'
    ENV.delete('VISUALCI_BUILD_ID')
    ENV['VISUALCI_SHARD'] = '2'
    VisualCI.cli = @cli
    VisualCI.reset!
  end

  def teardown
    ENV.delete('VISUALCI_TOKEN')
    ENV.delete('VISUALCI_SHARD')
  end

  def test_queues_and_flushes_with_a_local_build
    pdf = File.join(@dir, 'invoice.pdf')
    File.write(pdf, '%PDF-1.4')
    assert VisualCI.snapshot('invoice_typical', pdf, engine: 'mutool')
    assert_equal 'build-123', VisualCI.flush
    calls = File.readlines(@log, chomp: true)
    assert_equal 'build create --mode local --subset', calls[0]
    assert_match(/\Aupload --manifest .* --build build-123\z/, calls[1])
    assert_equal 'build finalize --build build-123 --shard 2', calls[2]
    manifest = JSON.parse(File.read(File.join(@dir, 'manifest.json')))
    assert_equal 'invoice_typical', manifest[0]['name']
    assert_equal 'mutool', manifest[0]['engine']
  end

  def test_text_snapshots_take_their_own_ignore_rules
    assert VisualCI.text_snapshot('invoice', { 'a' => 1 }, ignore: ['$.generated_at', /\d{4}-\d{2}/, 'Sent .*'])
    assert VisualCI.text_snapshot('page', '<p>hi</p>', format: :html, ignore: { text_patterns: ['id="\d+"'] })
    assert VisualCI.text_snapshot('log', "line\n")
    assert_raises(VisualCI::Error) { VisualCI.text_snapshot('x', 'y', ignore: { paths: ['$.a'] }) }
    VisualCI.flush
    manifest = JSON.parse(File.read(File.join(@dir, 'manifest.json')))
    assert_equal({ 'json_paths' => ['$.generated_at'], 'text_patterns' => ['\d{4}-\d{2}', 'Sent .*'] }, manifest[0]['ignore'])
    assert_equal({ 'json_paths' => [], 'text_patterns' => ['id="\d+"'] }, manifest[1]['ignore'])
    refute manifest[2].key?('ignore')
  end

  def test_a_local_run_checks_each_tests_snapshots_and_lists_every_change
    VisualCI.text_snapshot('fine', 'a')
    VisualCI.text_snapshot('first_changed', 'b')
    VisualCI.text_snapshot('second_changed', 'c')
    error = assert_raises(VisualCI::Changed) { VisualCI.check_queued! }
    assert_match(/2 snapshots changed in this test/, error.message)
    assert_match(%r{first_changed \(local-mac\) changed: https://app.visualci.com/x}, error.message)
    assert_match(/second_changed/, error.message)
    assert_empty VisualCI.check_queued, 'nothing left to check'
    VisualCI.text_snapshot('fine2', 'd')
    VisualCI.check_queued!
    assert_equal 'build-123', VisualCI.flush
    calls = File.readlines(@log, chomp: true)
    assert_equal 1, calls.count { |c| c.start_with?('build create') }
    assert_equal 'build finalize --build build-123 --shard 2', calls.last
  end

  def test_ci_runs_dont_check_per_test
    ENV['VISUALCI_BUILD_ID'] = 'ci-build'
    VisualCI.text_snapshot('first_changed', 'b')
    assert_empty VisualCI.check_queued
  ensure
    ENV.delete('VISUALCI_BUILD_ID')
  end

  def test_queues_text_and_json_snapshots_with_their_format
    assert VisualCI.text_snapshot('api/users', { 'b' => 1, 'a' => [1, 2] })
    assert VisualCI.text_snapshot('page', '<p>hi</p>', format: :html)
    assert VisualCI.text_snapshot('log', "line\n")
    assert_raises(VisualCI::Error) { VisualCI.text_snapshot('x', 'y', format: 'yaml') }
    VisualCI.flush
    manifest = JSON.parse(File.read(File.join(@dir, 'manifest.json')))
    assert_equal %w[json html text], manifest.map { |m| m['format'] }
    assert_equal({ 'b' => 1, 'a' => [1, 2] }, JSON.parse(File.read(manifest[0]['path'])))
    assert manifest[1]['path'].end_with?('.html')
  end

  def test_uses_the_ci_build
    ENV['VISUALCI_BUILD_ID'] = 'ci-build'
    pdf = File.join(@dir, 'a.pdf')
    File.write(pdf, '%PDF-1.4')
    VisualCI.snapshot('a', pdf)
    assert_equal 'ci-build', VisualCI.flush
    refute_includes File.read(@log), 'build create'
  ensure
    ENV.delete('VISUALCI_BUILD_ID')
  end

  def test_disabled_without_a_token
    ENV.delete('VISUALCI_TOKEN')
    refute VisualCI.snapshot('a', __FILE__)
    assert_nil VisualCI.flush
  end
end
