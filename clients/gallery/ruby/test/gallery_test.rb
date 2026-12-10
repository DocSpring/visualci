# frozen_string_literal: true

require 'minitest/autorun'
require 'json'
require 'socket'
require_relative '../lib/visualci/gallery'

# The gallery contract's golden fixtures (../contract): every fixture's manifest and options give exactly its
# model.json and gallery.html, and every manifest in errors/ and option in option-errors/ is refused.
class GalleryContractTest < Minitest::Test
  CONTRACT = File.expand_path('../../contract', __dir__)
  OPTION_NAMES = { 'headingLevel' => :heading_level, 'groupOrder' => :group_order, 'themeSwitch' => :theme_switch,
                   'seeAll' => :see_all, 'deepLinks' => :deep_links,
                   'transitionDuration' => :transition_duration, 'newBadges' => :new_badges,
                   'tabPaths' => :tab_paths }.freeze

  def self.options(json)
    json.to_h { |k, v| [OPTION_NAMES.fetch(k, k.to_sym), v] }
  end

  def read(path) = JSON.parse(File.read(path, encoding: 'UTF-8'))

  Dir[File.join(CONTRACT, 'fixtures', '*')].each do |dir|
    name = File.basename(dir)
    define_method("test_fixture_#{name}") do
      manifest = read(File.join(dir, 'manifest.json'))
      options = self.class.options(read(File.join(dir, 'options.json')))
      assert_equal read(File.join(dir, 'model.json')), VisualCI::Gallery.model(manifest, **options)
      assert_equal File.read(File.join(dir, 'gallery.html'), encoding: 'UTF-8'), VisualCI::Gallery.render(manifest, **options)
    end
  end

  # A refusal's message, word for word: <name>.message beside <name>.json.
  def assert_refused(path)
    error = assert_raises(VisualCI::Gallery::Error) { yield }
    assert_equal File.read(path.sub(/\.json\z/, '.message'), encoding: 'UTF-8'), "#{error.message}\n"
  end

  Dir[File.join(CONTRACT, 'errors', '*.json')].each do |path|
    define_method("test_refuses_manifest_#{File.basename(path, '.json')}") do
      assert_refused(path) { VisualCI::Gallery.render(read(path)) }
    end
  end

  Dir[File.join(CONTRACT, 'option-errors', '*.json')].each do |path|
    define_method("test_refuses_option_#{File.basename(path, '.json')}") do
      manifest = read(File.join(CONTRACT, 'fixtures', 'visualci', 'manifest.json'))
      assert_refused(path) { VisualCI::Gallery.render(manifest, **self.class.options(read(path))) }
    end
  end

  # refs.json: the URL a ref reads, or the refusal's message.
  def test_refs
    cases = read(File.join(CONTRACT, 'refs.json'))
    refute_empty cases
    cases.each do |c|
      if c.key?('error')
        error = assert_raises(VisualCI::Gallery::Error, c.inspect) { VisualCI::Gallery.manifest_url(c['manifest'], c['ref']) }
        assert_equal c['error'], error.message
      else
        assert_equal c['url'], VisualCI::Gallery.manifest_url(c['manifest'], c['ref']), c.inspect
      end
    end
  end

  def test_has_fixtures
    refute_empty Dir[File.join(CONTRACT, 'fixtures', '*')]
  end
end

# contract/screenshots: each case's exact HTML and Markdown, and each refusal's message. Options that aren't an
# object (options-*.json) can't be keyword arguments, so they don't apply here.
class GalleryScreenshotTest < Minitest::Test
  DIR = File.expand_path('../../contract/screenshots', __dir__)

  def read(path) = JSON.parse(File.read(path, encoding: 'UTF-8'))
  def manifest = read(File.join(DIR, 'manifest.json'))
  def self.options(json) = json.to_h { |k, v| [k.to_sym, v] }

  Dir[File.join(DIR, 'cases', '*.json')].each do |path|
    name = File.basename(path, '.json')
    define_method("test_case_#{name}") do
      options = self.class.options(read(path))
      assert_equal File.read(path.sub(/\.json\z/, '.html'), encoding: 'UTF-8'), VisualCI::Gallery.screenshot(manifest, **options)
      assert_equal File.read(path.sub(/\.json\z/, '.md'), encoding: 'UTF-8'),
                   VisualCI::Gallery.screenshot_markdown(manifest, **options)
    end
  end

  Dir[File.join(DIR, 'errors', '*.json')].each do |path|
    define_method("test_refuses_#{File.basename(path, '.json')}") do
      json = read(path)
      next unless json.is_a?(Hash)

      %i[screenshot screenshot_markdown].each do |method|
        error = assert_raises(VisualCI::Gallery::Error) { VisualCI::Gallery.public_send(method, manifest, **self.class.options(json)) }
        assert_equal File.read(path.sub(/\.json\z/, '.message'), encoding: 'UTF-8'), "#{error.message}\n"
      end
    end
  end

  def test_has_cases
    refute_empty Dir[File.join(DIR, 'cases', '*.json')]
  end

  def test_symbol_values
    assert_equal VisualCI::Gallery.screenshot(manifest, screen: 'overview', theme: 'dark', loading: 'eager'),
                 VisualCI::Gallery.screenshot(manifest, screen: :overview, group: :Web, theme: :dark, loading: :eager)
  end
end

# Ruby spellings: symbol keys work as well as strings.
class GalleryOptionsTest < Minitest::Test
  MANIFEST = JSON.parse(File.read(File.expand_path('../../contract/fixtures/fleetlayer/manifest.json', __dir__), encoding: 'UTF-8'))

  def test_assets_points_at_the_bundled_files
    assert_equal File.expand_path('../app/assets', __dir__), VisualCI::Gallery::ASSETS
  end

  def test_symbol_keys
    html = VisualCI::Gallery.render(MANIFEST, title: nil, screens: { overview: { title: 'Overview!' } },
                                              see_all: { href: '/all' })
    assert_includes html, '<h3 class="vg-card-title">Overview!</h3>'
    assert_includes html, '<a href="/all">See all screenshots</a>'
  end

  def test_preload_symbol_keys
    model = VisualCI::Gallery.model(MANIFEST, preload: { count: 100, parallel: 2 })
    assert_equal({ 'fold' => 250, 'count' => 100, 'bytes' => 50_000_000, 'parallel' => 2 }, model['preload'])
    assert_nil VisualCI::Gallery.model(MANIFEST, preload: true)['preload']
    assert_equal 'off', VisualCI::Gallery.model(MANIFEST, preload: false)['preload']
  end

  def test_text_symbol_keys
    model = VisualCI::Gallery.model(MANIFEST, text: { label: 'Captures', close: 'Fermer', and: nil }, deep_links: true)
    assert_equal 'Captures', model['title']
    assert_equal VisualCI::Gallery::TEXT_DEFAULTS.merge('label' => 'Captures', 'close' => 'Fermer'), model['text']
    html = VisualCI::Gallery.render(MANIFEST, text: { label: 'Captures', close: 'Fermer' }, deep_links: true)
    assert_includes html, 'aria-label="Fermer"'
    assert_includes html, ' data-vg-links>'
  end

  def test_search_zoom_and_new_badges
    model = VisualCI::Gallery.model(MANIFEST)
    assert_equal [false, true, nil], model.values_at('search', 'zoom', 'newBadges')
    model = VisualCI::Gallery.model(MANIFEST, search: true, zoom: false, new_badges: true)
    assert_equal [true, false, 30], model.values_at('search', 'zoom', 'newBadges')
    refute VisualCI::Gallery.model(MANIFEST, search: true, layout: :strip)['search']
    html = VisualCI::Gallery.render(MANIFEST, search: 1, zoom: false, new_badges: 7, text: { search: 'Chercher' })
    assert_includes html, ' data-vg-zoom="off" data-vg-new="7">'
    assert_includes html, 'placeholder="Chercher"'
    assert_includes html, '<p class="vg-empty" role="status" hidden>No screens match</p>'
  end

  # The Version switch carries the options in the contract's spelling, whatever keys and values Ruby gave them.
  def test_versions_options_in_contract_spelling
    manifest = JSON.parse(File.read(File.expand_path('../../contract/fixtures/versions/manifest.json', __dir__), encoding: 'UTF-8'))
    model = VisualCI::Gallery.model(manifest, versions: true, title: nil, heading_level: 3.0, theme_switch: false,
                                              groups: { app: { fit: :contain } }, preload: { count: nil }, search: nil)
    assert_equal '{"groups":{"app":{"fit":"contain"}},"headingLevel":3,"preload":{"count":null},"themeSwitch":false,' \
                 '"title":null,"versions":true}', model['versions']['options']
    assert_nil VisualCI::Gallery.model(manifest)['versions']
    assert_nil VisualCI::Gallery.model(manifest, versions: true, layout: :strip)['versions']
    assert_nil VisualCI::Gallery.model(MANIFEST, versions: true)['versions']
  end

  def test_parse_shot_and_titles
    assert_equal({ key: 'shots/app/billing', values: { 'theme' => 'dark' }, x2: true, css_width: 1440 },
                 VisualCI::Gallery.parse_shot('shots/app/billing/1440-dark-2x'))
    assert_equal 'SSig', VisualCI::Gallery.humanize(['ßig'])
    assert_equal 'New session', VisualCI::Gallery.humanize(['newSession'])
    assert_equal 'API keys', VisualCI::Gallery.humanize(['APIKeys'])
    assert_equal 'iOS settings', VisualCI::Gallery.humanize(['iOSSettings'])
    assert_equal 'Settings, profile', VisualCI::Gallery.humanize(['Settings', 'Profile'])
    assert_equal 'iPhone home', VisualCI::Gallery.humanize(['iPhone-home'])
    assert_equal 'os', VisualCI::Gallery.slugify('İOS')
  end

  # Values and the width in any order, a size by name, and names that are only a width or only values.
  def test_parse_shot_peels_values
    {
      'home-1440-light' => { key: 'home', values: { 'theme' => 'light' }, x2: false, css_width: 1440 },
      'home-phone-dark' => { key: 'home', values: { 'theme' => 'dark', 'size' => 'phone' }, x2: false, css_width: nil },
      'shots/home/phone-light' => { key: 'shots/home', values: { 'theme' => 'light', 'size' => 'phone' }, x2: false,
                                    css_width: nil },
      'issues/1440' => { key: 'issues', values: {}, x2: false, css_width: 1440 },
      'issues/390-2x' => { key: 'issues', values: {}, x2: true, css_width: 390 },
      'overview-1440' => { key: 'overview-1440', values: {}, x2: false, css_width: nil },
      'light' => { key: 'light', values: {}, x2: false, css_width: nil },
      '1440-dark' => { key: '1440-dark', values: {}, x2: false, css_width: nil },
      'a-1440-2x' => { key: 'a-1440-2x', values: {}, x2: false, css_width: nil },
      "x/\u0661\u0664\u0664\u0660-light" => { key: "x/\u0661\u0664\u0664\u0660", values: { 'theme' => 'light' }, x2: false,
                                                css_width: nil },
      "a-light-1440\n" => { key: "a-light-1440\n", values: {}, x2: false, css_width: nil },
      'logo.PNG' => { key: 'logo', values: {}, x2: false, css_width: nil }
    }.each { |name, shot| assert_equal shot, VisualCI::Gallery.parse_shot(name), name }
  end

  def test_parse_shot_peels_the_longest_value_key_a_dimension_at_most_once
    manifest = { 'groups' => [{ 'name' => 'G', 'items' => [{ 'name' => 'a', 'url' => 'https://x/a', 'width' => 1, 'height' => 1 }] }] }
    dims = VisualCI::Gallery.model(manifest, dimensions: [
                                     { key: 'theme', values: [{ key: 'light' }, { key: 'dark' }, { key: 'high-contrast' }] },
                                     { key: 'lang', values: [{ key: 'en' }, { key: 'fr' }] }
                                   ])['dimensions']
    assert_equal({ key: 'pricing', values: { 'theme' => 'high-contrast', 'lang' => 'fr' }, x2: false, css_width: nil },
                 VisualCI::Gallery.parse_shot('pricing-high-contrast-fr', dims))
    assert_equal({ key: 'dark', values: { 'theme' => 'light' }, x2: false, css_width: nil },
                 VisualCI::Gallery.parse_shot('dark-light', dims))
  end

  def test_refuses_a_screen_with_one_theme_at_a_size
    item = ->(name, w = 1440, h = 900) { { 'name' => name, 'url' => "https://x/#{name}.png", 'width' => w, 'height' => h } }
    manifest = { 'groups' => [{ 'name' => 'G', 'items' => [item.call('a-light-1440'), item.call('a-dark-1440'),
                                                           item.call('a-light-390', 390, 844)] }] }
    error = assert_raises(VisualCI::Gallery::Error) { VisualCI::Gallery.model(manifest) }
    assert_equal 'gallery screen a in group G has no dark phone screenshot', error.message
  end
end

# fetch: the manifest over HTTP, and a clear error when it can't be read.
class GalleryFetchTest < Minitest::Test
  def serve(status, body, headers = '')
    server = TCPServer.new('127.0.0.1', 0)
    thread = Thread.new do
      loop do
        client = server.accept
        client.gets
        while (line = client.gets) && line != "\r\n"; end
        client.write("HTTP/1.1 #{status}\r\nContent-Type: application/json\r\nContent-Length: #{body.bytesize}\r\n" \
                     "#{headers}Connection: close\r\n\r\n#{body}")
        client.close
      end
    end
    yield "http://127.0.0.1:#{server.addr[1]}/g/acme/web/gallery.json"
  ensure
    thread&.kill
    server&.close
  end

  def test_follows_redirects
    serve('200 OK', '{"groups": []}') do |target|
      serve('302 Found', '', "Location: #{target}\r\n") do |url|
        assert_equal({ 'groups' => [] }, VisualCI::Gallery.fetch(url, attempts: 1))
      end
    end
  end

  def test_fetches_and_parses
    serve('200 OK', '{"groups":[]}') do |url|
      assert_equal({ 'groups' => [] }, VisualCI::Gallery.fetch(url))
    end
  end

  def test_raises_naming_the_url
    serve('503 Service Unavailable', 'down') do |url|
      error = assert_raises(VisualCI::Gallery::Error) { VisualCI::Gallery.fetch(url, attempts: 1) }
      assert_equal "The screenshots gallery couldn't read #{url}: HTTP 503", error.message
    end
  end

  def test_fetches_a_version
    serve('200 OK', '{"groups":[]}') do |url|
      assert_equal({ 'groups' => [] }, VisualCI::Gallery.fetch(url, ref: 'v2.0.0', attempts: 1))
    end
    serve('404 Not Found', 'missing') do |url|
      error = assert_raises(VisualCI::Gallery::Error) { VisualCI::Gallery.fetch(url, ref: 'v2.0.0', attempts: 1) }
      assert_equal "The screenshots gallery couldn't read #{url.delete_suffix('.json')}@v2-0-0.json: HTTP 404", error.message
    end
  end

  def test_refuses_a_bad_ref_before_fetching
    error = assert_raises(VisualCI::Gallery::Error) { VisualCI::Gallery.fetch('http://127.0.0.1:1/g/acme/web/gallery.json', ref: 'Latest') }
    assert_equal 'gallery option ref is invalid', error.message
  end

  def test_raises_on_bad_json
    serve('200 OK', 'not json') do |url|
      assert_raises(VisualCI::Gallery::Error) { VisualCI::Gallery.fetch(url, attempts: 1) }
    end
  end
end
