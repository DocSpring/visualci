# frozen_string_literal: true

require_relative '../visualci'

module VisualCI
  # RSpec helpers. `require 'visualci/rspec'` in spec_helper and include VisualCI::RSpec.
  #
  # The helpers don't fail the example: changes are reviewed on VisualCI, where a GitHub check waits for approval.
  # Projects in `strict` mode fail the CI step instead (`visualci build finalize --wait`).
  module RSpec
    def expect_pdf_to_match_visual(name, pdf_path, engine: nil, threshold: nil, platform: '')
      VisualCI.snapshot(name, pdf_path, engine: engine&.to_s, threshold: threshold, platform: platform)
    end

    def expect_image_to_match_visual(name, image_path, threshold: nil, platform: '')
      VisualCI.snapshot(name, image_path, threshold: threshold, platform: platform)
    end

    # Snapshot tests reviewed on VisualCI: a changed snapshot doesn't fail the example. `ignore:` takes values that
    # change on every run, for this snapshot only (see VisualCI.text_snapshot).
    def expect_text_to_match_snapshot(name, text, platform: '', ignore: nil)
      VisualCI.text_snapshot(name, text.to_s, format: 'text', platform: platform, ignore: ignore)
    end

    # A Hash, an Array or a JSON string. Key order and formatting don't matter.
    #
    #   expect_json_to_match_snapshot('invoice', data, ignore: ['$.generated_at', '$.items[*].id'])
    def expect_json_to_match_snapshot(name, value, platform: '', ignore: nil)
      value = JSON.parse(value) if value.is_a?(String)
      VisualCI.text_snapshot(name, value, format: 'json', platform: platform, ignore: ignore)
    end

    # Attribute order and whitespace between tags don't matter.
    def expect_html_to_match_snapshot(name, html, platform: '', ignore: nil)
      VisualCI.text_snapshot(name, html.to_s, format: 'html', platform: platform, ignore: ignore)
    end
  end
end
