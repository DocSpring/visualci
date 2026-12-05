# frozen_string_literal: true

require 'erb'
require 'json'
require 'rack'
require 'securerandom'
require 'visualci/gallery'

# The gallery's HTML, rendered once at boot from the file fetch_screenshots.rb wrote.
manifest = JSON.parse(File.read(File.join(__dir__, 'screenshots.json')))
gallery = VisualCI::Gallery.render(manifest, title: 'Screenshots', heading_level: 1,
                                             screens: { 'overview' => { title: 'Overview' } })
page = ERB.new(File.read(File.join(__dir__, 'screenshots.html.erb')))

# visualci_gallery.js and visualci_gallery.css from the gem, at /assets/javascripts/… and /assets/stylesheets/….
# They change only with the gem's version, which the page puts in their URLs.
assets = File.join(Gem.loaded_specs.fetch('visualci-gallery').full_gem_path, 'app/assets')
map '/assets' do
  run Rack::Files.new(assets, 'cache-control' => 'public, max-age=31536000, immutable')
end

run lambda { |env|
  next [404, { 'content-type' => 'text/plain' }, ['Not found']] unless env['PATH_INFO'] == '/'

  nonce = SecureRandom.base64(16)
  html = page.result_with_hash(gallery: gallery, nonce: nonce, version: VisualCI::Gallery::VERSION)
  [200, { 'content-type' => 'text/html; charset=utf-8',
          'content-security-policy' => "default-src 'self'; img-src 'self' https://app.visualci.com; " \
                                       "script-src 'self' 'nonce-#{nonce}'" }, [html]]
}
