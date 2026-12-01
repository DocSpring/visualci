# frozen_string_literal: true

require_relative 'lib/visualci/version'

Gem::Specification.new do |s|
  s.name = 'visualci'
  s.version = VisualCI::VERSION
  s.summary = 'VisualCI for RSpec: visual and snapshot tests for PDFs, screenshots, JSON, HTML and text'
  s.description = 'Queues PDFs, images and JSON, HTML or text snapshots during a test run and uploads them at ' \
                  'the end with the visualci CLI. Rendering, diffing and review happen on the VisualCI server, ' \
                  'where a coding agent can approve each change over MCP.'
  s.authors = ['DocSpring']
  s.homepage = 'https://visualci.com'
  s.license = 'Apache-2.0'
  s.required_ruby_version = '>= 3.1'
  s.files = Dir['lib/**/*.rb'] + ['README.md']
  s.metadata = {
    'homepage_uri' => 'https://visualci.com',
    'documentation_uri' => 'https://visualci.com/docs/screenshots/#ruby-and-rspec',
    'source_code_uri' => 'https://github.com/DocSpring/visualci',
    'bug_tracker_uri' => 'https://github.com/DocSpring/visualci/issues',
    'rubygems_mfa_required' => 'true'
  }
end
