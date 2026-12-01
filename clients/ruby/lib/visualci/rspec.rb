# frozen_string_literal: true

require_relative '../visualci'

module VisualCI
  # RSpec helpers. `require 'visualci/rspec'` in spec_helper and include VisualCI::RSpec.
  #
  # In CI the helpers don't fail the example: changes are reviewed on VisualCI, where a GitHub check waits for
  # approval. Projects in `strict` mode fail the CI step instead (`visualci build finalize --wait`).
  #
  # In a local run (no VISUALCI_BUILD_ID), each example's snapshots are compared when it ends, and the example fails
  # once, listing every snapshot it changed with its link, so a long feature spec shows all its changes in one run.
  # With VISUALCI_FAIL_FAST set, the first changed snapshot fails the example straight away.
  module RSpec
    def expect_pdf_to_match_visual(name, pdf_path, engine: nil, threshold: nil, platform: '')
      visualci_checked { VisualCI.snapshot(name, pdf_path, engine: engine&.to_s, threshold: threshold, platform: platform) }
    end

    def expect_image_to_match_visual(name, image_path, threshold: nil, platform: '')
      visualci_checked { VisualCI.snapshot(name, image_path, threshold: threshold, platform: platform) }
    end

    # Snapshot tests reviewed on VisualCI: a changed snapshot doesn't fail the example. `ignore:` takes values that
    # change on every run, for this snapshot only (see VisualCI.text_snapshot).
    def expect_text_to_match_snapshot(name, text, platform: '', ignore: nil)
      visualci_checked { VisualCI.text_snapshot(name, text.to_s, format: 'text', platform: platform, ignore: ignore) }
    end

    # A Hash, an Array or a JSON string. Key order and formatting don't matter.
    #
    #   expect_json_to_match_snapshot('invoice', data, ignore: ['$.generated_at', '$.items[*].id'])
    def expect_json_to_match_snapshot(name, value, platform: '', ignore: nil)
      value = JSON.parse(value) if value.is_a?(String)
      visualci_checked { VisualCI.text_snapshot(name, value, format: 'json', platform: platform, ignore: ignore) }
    end

    # Attribute order and whitespace between tags don't matter.
    def expect_html_to_match_snapshot(name, html, platform: '', ignore: nil)
      visualci_checked { VisualCI.text_snapshot(name, html.to_s, format: 'html', platform: platform, ignore: ignore) }
    end

    private

    def visualci_checked
      result = yield
      VisualCI.check_queued! if result && VisualCI.fail_fast?
      result
    end
  end
end

# Local runs: compare each example's snapshots when it ends and fail it once with every change.
if defined?(RSpec) && RSpec.respond_to?(:configure)
  RSpec.configure do |config|
    config.after(:each) { VisualCI.check_queued! }
  end
end
