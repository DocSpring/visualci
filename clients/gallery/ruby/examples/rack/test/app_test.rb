# frozen_string_literal: true

# Runs the example as a deploy would: fetch_screenshots.rb reads the manifest (the contract's fleetlayer fixture,
# served locally), then config.ru serves the page and the gem's assets through Rack::MockRequest. Run it from
# examples/rack, after bin/assets in clients/gallery/ruby:
#
#   bundle install && bundle exec ruby test/app_test.rb

require 'minitest/autorun'
require 'net/http'
require 'json'
require 'open3'
require 'rack'
require 'rack/mock'
require 'socket'
require 'visualci/gallery'

class RackAppTest < Minitest::Test
  ROOT = File.expand_path('..', __dir__)
  FIXTURE = File.expand_path('../../../../contract/fixtures/fleetlayer/manifest.json', __dir__)
  MANIFEST_FILE = File.join(ROOT, 'screenshots.json')
  MANIFEST = JSON.parse(File.read(FIXTURE))

  # VisualCI, standing in: the manifest, a manifest with nothing to show, and an outage.
  SERVER = TCPServer.new('127.0.0.1', 0)
  Thread.new do
    loop do
      client = SERVER.accept
      path = client.gets.to_s.split[1]
      while (line = client.gets) && line != "\r\n"; end
      status, body = case path
                     when '/g/acme/web/gallery.json' then ['200 OK', File.read(FIXTURE)]
                     when '/g/acme/empty/gallery.json' then ['200 OK', '{"groups": []}']
                     else ['503 Service Unavailable', 'down']
                     end
      client.write("HTTP/1.1 #{status}\r\nContent-Type: application/json\r\nContent-Length: #{body.bytesize}\r\n" \
                   "Connection: close\r\n\r\n#{body}")
      client.close
    end
  end
  VISUALCI = "http://127.0.0.1:#{SERVER.addr[1]}/g/acme".freeze

  def self.fetch(url)
    Open3.capture2e({ 'SCREENSHOTS_URL' => url }, RbConfig.ruby, 'fetch_screenshots.rb', chdir: ROOT)
  end

  # What a deploy does before the site serves a request.
  File.delete(MANIFEST_FILE) if File.exist?(MANIFEST_FILE)
  output, status = fetch("#{VISUALCI}/web.json")
  abort "fetch_screenshots.rb failed:\n#{output}" unless status.success?
  app = Rack::Builder.parse_file(File.join(ROOT, 'config.ru'))
  APP = Rack::MockRequest.new(app.is_a?(Array) ? app.first : app)

  def test_the_fetch_writes_the_manifest
    assert_equal MANIFEST, JSON.parse(File.read(MANIFEST_FILE))
  end

  def test_the_page_has_the_gallery_and_hydrates_it
    response = APP.get('/')
    assert_equal 200, response.status
    expected = VisualCI::Gallery.render(MANIFEST, title: 'Screenshots', heading_level: 1,
                                                  screens: { 'overview' => { title: 'Overview' } })
    assert_equal expected, response.body[%r{<section class="vg".*?</section>\n}m]

    version = VisualCI::Gallery::VERSION
    assert_includes response.body, %(<link rel="stylesheet" href="/assets/stylesheets/visualci_gallery.css?v=#{version}">)
    assert_includes response.body, %(<script src="/assets/javascripts/visualci_gallery.js?v=#{version}"></script>)
    nonce = response.headers['content-security-policy'][/'nonce-([^']+)'/, 1]
    assert_includes response.body, %(<script nonce="#{nonce}">\n  document.querySelectorAll('[data-vg]').forEach(function (el) { VisualCIGallery.hydrate(el); });)
    assert_includes response.headers['content-security-policy'], "img-src 'self' https://app.visualci.com"
    refute_equal nonce, APP.get('/').headers['content-security-policy'][/'nonce-([^']+)'/, 1], 'a nonce per request'
  end

  def test_the_assets_come_from_the_gem
    js = APP.get('/assets/javascripts/visualci_gallery.js')
    assert_equal 200, js.status
    assert_includes js.body, '/*! visualci-gallery | Apache-2.0'
    assert_includes js.headers['cache-control'], 'immutable'
    css = APP.get('/assets/stylesheets/visualci_gallery.css')
    assert_equal 200, css.status
    assert_includes css.body, '--vg-ink: currentColor;'
    assert_equal 404, APP.get('/elsewhere').status
  end

  def test_the_fetch_fails_when_the_manifest_cant_be_read
    before = File.read(MANIFEST_FILE)
    output, status = self.class.fetch("#{VISUALCI}/down.json")
    refute status.success?
    assert_includes output, "The screenshots gallery couldn't read #{VISUALCI}/down.json: HTTP 503 (VisualCI::Gallery::Error)"

    output, status = self.class.fetch("#{VISUALCI}/empty.json")
    refute status.success?
    assert_includes output, 'the gallery manifest has no screenshots to show'
    assert_equal before, File.read(MANIFEST_FILE), 'a failed fetch leaves the deployed file alone'
  end

  # `rackup` loads only Rack::Builder before config.ru, so this catches a require config.ru forgot.
  def test_rackup_serves_it
    port = TCPServer.open('127.0.0.1', 0) { |s| s.addr[1] }
    pid = spawn(RbConfig.ruby, '-S', 'rackup', '-o', '127.0.0.1', '-p', port.to_s, chdir: ROOT, %i[out err] => File::NULL)
    page = nil
    50.times do
      page = Net::HTTP.get_response(URI("http://127.0.0.1:#{port}/"))
      break
    rescue Errno::ECONNREFUSED
      sleep 0.2
    end
    assert_equal '200', page&.code
    assert_includes page.body, '<section class="vg"'
    assert_equal '200', Net::HTTP.get_response(URI("http://127.0.0.1:#{port}/assets/javascripts/visualci_gallery.js")).code
  ensure
    Process.kill('TERM', pid) if pid
    Process.wait(pid) if pid
  end

  def test_the_site_wont_boot_without_the_manifest
    Dir.mktmpdir do |dir|
      FileUtils.cp([File.join(ROOT, 'config.ru'), File.join(ROOT, 'screenshots.html.erb')], dir)
      assert_raises(Errno::ENOENT) { Rack::Builder.parse_file(File.join(dir, 'config.ru')) }
    end
  end
end
