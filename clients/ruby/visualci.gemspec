# frozen_string_literal: true

require_relative 'lib/visualci/version'

Gem::Specification.new do |s|
  s.name = 'visualci'
  s.version = VisualCI::VERSION
  s.summary = 'VisualCI client for RSpec: visual regression tests for PDFs, screenshots and images'
  s.description = 'Queues PDFs and images as VisualCI snapshots during a test run and uploads them at the end ' \
                  'with the visualci CLI. Rendering, diffing and review happen on the VisualCI server.'
  s.authors = ['DocSpring']
  s.homepage = 'https://visualci.com'
  s.license = 'Apache-2.0'
  s.required_ruby_version = '>= 3.1'
  s.files = Dir['lib/**/*.rb'] + ['README.md']
  s.metadata = { 'source_code_uri' => 'https://github.com/DocSpring/visualci', 'rubygems_mfa_required' => 'true' }
end
