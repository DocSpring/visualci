# frozen_string_literal: true

# Writes screenshots.json from VisualCI's gallery manifest. Run it when the site is deployed: it fails, and fails the
# deploy, when the manifest can't be read or has nothing to show.
require 'json'
require 'visualci/gallery'

url = ENV.fetch('SCREENSHOTS_URL', 'https://app.visualci.com/g/acme/web/gallery.json')
manifest = VisualCI::Gallery.fetch(url) # raises VisualCI::Gallery::Error
VisualCI::Gallery.render(manifest) # raises when it has nothing to show
File.write(File.join(__dir__, 'screenshots.json'), JSON.pretty_generate(manifest))
