# frozen_string_literal: true

# The manifest as VisualCI serves it now, cached for ten minutes, or the deployed file when VisualCI can't be read.
module LiveScreenshots
  def self.manifest
    Rails.cache.fetch('visualci/screenshots', expires_in: 10.minutes) do
      manifest = VisualCI::Gallery.fetch(Screenshots::URL, timeout: 2, attempts: 1)
      VisualCI::Gallery.model(manifest) # raises when it has nothing to show
      manifest
    rescue VisualCI::Gallery::Error => e
      Rails.logger.warn(e.message)
      Screenshots.manifest
    end
  end
end
