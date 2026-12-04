# frozen_string_literal: true

require_relative 'lib/visualci/gallery/version'

Gem::Specification.new do |s|
  s.name = 'visualci-gallery'
  s.version = VisualCI::Gallery::VERSION
  s.summary = 'A screenshots page from a VisualCI public gallery, rendered in Ruby or Rails'
  s.description = 'Fetches a VisualCI public gallery manifest and renders a screenshots page (tabs, light and dark, ' \
                  'desktop and phone, a full-size view) as the markup the visualci-gallery JS library hydrates. ' \
                  'Includes a Rails helper and the library\'s script and stylesheet for the asset pipeline.'
  s.authors = ['DocSpring']
  s.homepage = 'https://visualci.com/docs/gallery/'
  s.license = 'Apache-2.0'
  s.required_ruby_version = '>= 3.1'
  s.files = Dir['lib/**/*.rb'] + Dir['app/assets/**/*.{js,css}'] + ['README.md', 'LICENSE']
  s.metadata = {
    'homepage_uri' => 'https://visualci.com/docs/gallery/',
    'source_code_uri' => 'https://github.com/DocSpring/visualci/tree/main/clients/gallery/ruby',
    'bug_tracker_uri' => 'https://github.com/DocSpring/visualci/issues',
    'rubygems_mfa_required' => 'true'
  }
end
