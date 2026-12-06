# frozen_string_literal: true

# The project's gallery manifest, read from the file `bin/rails screenshots:fetch` writes when the app is deployed.
module Screenshots
  URL = ENV.fetch('SCREENSHOTS_URL', 'https://app.visualci.com/g/acme/web/gallery.json')
  PATH = Rails.root.join('config/screenshots.json')

  def self.manifest
    @manifest ||= JSON.parse(File.read(PATH))
  end
end
