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
  end
end
