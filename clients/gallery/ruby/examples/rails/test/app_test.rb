# frozen_string_literal: true

# Boots the example app for real: the deploy task fetches the manifest (the contract's fleetlayer fixture, served
# locally), then the screenshots page and the homepage are requested through Rails' integration session. Run it from
# examples/rails, after bin/assets in clients/gallery/ruby:
#
#   bundle install && bundle exec ruby test/app_test.rb
#   BUNDLE_GEMFILE=Gemfile.sprockets bundle install && BUNDLE_GEMFILE=Gemfile.sprockets bundle exec ruby test/app_test.rb

require 'json'
require 'open3'
require 'socket'

ROOT = File.expand_path('..', __dir__)
FIXTURE = File.expand_path('../../../../contract/fixtures/fleetlayer/manifest.json', __dir__)
ASSETS = File.expand_path('../../../app/assets/javascripts/visualci_gallery.js', __dir__)
abort "No #{ASSETS}: run bin/assets in clients/gallery/ruby first" unless File.exist?(ASSETS)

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
VISUALCI = "http://127.0.0.1:#{SERVER.addr[1]}/g/acme"

def deploy_task(url)
  Open3.capture2e({ 'SCREENSHOTS_URL' => url, 'RAILS_ENV' => 'test' }, 'bin/rails', 'screenshots:fetch', chdir: ROOT)
end

# What a deploy does before the app serves a request.
MANIFEST_FILE = File.join(ROOT, 'config/screenshots.json')
File.delete(MANIFEST_FILE) if File.exist?(MANIFEST_FILE)
output, status = deploy_task("#{VISUALCI}/web.json")
abort "bin/rails screenshots:fetch failed:\n#{output}" unless status.success?

ENV['RAILS_ENV'] = 'test'
ENV['SCREENSHOTS_URL'] = "#{VISUALCI}/web.json"
require_relative '../config/environment'
require 'rails/test_help'

class AppTest < ActionDispatch::IntegrationTest
  MANIFEST = JSON.parse(File.read(FIXTURE))

  def gallery(body) = body[%r{<section class="vg".*?</section>\n}m]

  def test_the_deploy_task_writes_the_manifest
    assert_equal MANIFEST, JSON.parse(File.read(MANIFEST_FILE))
  end

  def test_the_screenshots_page_renders_the_gallery
    get '/screenshots'
    assert_response :success
    expected = VisualCI::Gallery.render(
      MANIFEST,
      title: nil,
      order: %w[overview access ios/sessions],
      group_order: %w[Web iPhone],
      screens: { 'overview' => { title: 'Overview', caption: 'Everything that needs you, on one page.' },
                 'ios/sessions' => { title: 'Sessions' } },
      groups: { 'Mac approver' => { size: 'desktop', fit: 'contain' } }
    )
    assert_equal expected, gallery(response.body)
    assert_includes response.body, '<button type="button" data-vg-set="dark" aria-pressed="false">Dark</button>'
  end

  def test_the_homepage_shows_a_strip_with_a_link_to_every_screenshot
    get '/'
    assert_response :success
    expected = VisualCI::Gallery.render(MANIFEST, title: 'See it in action', layout: 'strip', credit: false,
                                                  see_all: { href: '/screenshots' })
    assert_equal expected, gallery(response.body)
    assert_includes response.body, '<p class="vg-see-all"><a href="/screenshots">See all screenshots</a></p>'
  end

  def test_the_assets_come_from_the_gem
    get '/screenshots'
    css = response.body[%r{<link rel="stylesheet" href="(/assets/visualci_gallery-\w+\.css)" />}, 1]
    js = response.body[%r{<script src="(/assets/visualci_gallery-\w+\.js)"></script>}, 1]
    app_css = response.body[%r{<link rel="stylesheet" href="(/assets/application-\w+\.css)" />}, 1]
    assert css && js && app_css, response.body
    assert response.body.index(css) < response.body.index(app_css), "the site's stylesheet comes after the gallery's"

    get js
    assert_response :success
    assert_includes response.body, '/*! visualci-gallery | Apache-2.0'
    get css
    assert_response :success
    assert_includes response.body, '--vg-ink: currentColor;'
    get app_css
    assert_includes response.body, '--vg-ink: var(--ink);'
  end

  # Sprockets serves only what's on its precompile list (and checks it in tests): the gem's engine adds its files.
  def test_the_asset_pipeline_is_the_one_the_gemfile_names
    sprockets = File.basename(ENV.fetch('BUNDLE_GEMFILE', 'Gemfile')) == 'Gemfile.sprockets'
    assert_equal sprockets, !defined?(Sprockets::Railtie).nil?
    assert_equal !sprockets, !defined?(Propshaft).nil?
    assert_includes Rails.application.config.assets.precompile, 'visualci_gallery.js' if sprockets
  end

  def test_the_gallery_hydrates_under_the_content_security_policy
    get '/screenshots'
    policy = response.headers['Content-Security-Policy']
    assert_includes policy, "img-src 'self' https://app.visualci.com"
    nonce = policy[/script-src 'self' 'nonce-([^']+)'/, 1]
    assert nonce, policy
    script = response.body[%r{<script nonce="#{Regexp.escape(nonce)}">(.*?)</script>}m, 1]
    assert_includes script.to_s, "document.querySelectorAll('[data-vg]').forEach(function (el) { VisualCIGallery.hydrate(el); });"
    assert response.body.index('VisualCIGallery.hydrate') > response.body.index('</section>'), 'hydrates after the markup'
  end

  def test_the_cached_manifest_falls_back_to_the_deployed_file
    Rails.cache.clear
    assert_equal MANIFEST, LiveScreenshots.manifest

    Rails.cache.clear
    with_url("#{VISUALCI}/down.json") { assert_equal MANIFEST, LiveScreenshots.manifest }
    Rails.cache.clear
    with_url("#{VISUALCI}/empty.json") { assert_equal MANIFEST, LiveScreenshots.manifest }
  end

  def test_assets_precompile_fetches_the_screenshots_first
    require 'rake'
    Rails.application.load_tasks
    assert_includes Rake::Task['assets:precompile'].prerequisites, 'screenshots:fetch'
  end

  def test_the_deploy_task_fails_when_the_manifest_cant_be_read
    before = File.read(MANIFEST_FILE)
    output, status = deploy_task("#{VISUALCI}/down.json")
    refute status.success?
    assert_includes output, "The screenshots gallery couldn't read #{VISUALCI}/down.json: HTTP 503"

    output, status = deploy_task("#{VISUALCI}/empty.json")
    refute status.success?
    assert_includes output, 'the gallery manifest has no screenshots to show'
    assert_equal before, File.read(MANIFEST_FILE), 'a failed fetch leaves the deployed file alone'
  end

  private

  def with_url(url)
    old = Screenshots::URL
    Screenshots.send(:remove_const, :URL)
    Screenshots.const_set(:URL, url)
    yield
  ensure
    Screenshots.send(:remove_const, :URL)
    Screenshots.const_set(:URL, old)
  end
end
