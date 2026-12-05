# frozen_string_literal: true

require 'json'
require 'net/http'
require 'uri'
require_relative 'gallery/version'

module VisualCI
  # A screenshots page from a VisualCI public gallery manifest (https://visualci.com/docs/gallery/), rendered as the
  # gallery contract's markup (clients/gallery/contract/SPEC.md in DocSpring/visualci), byte for byte what the
  # visualci-gallery JS library renders and hydrates.
  #
  #   manifest = VisualCI::Gallery.fetch('https://app.visualci.com/g/acme/web.json')   # raises when it can't
  #   html = VisualCI::Gallery.render(manifest, title: nil, screens: { 'overview' => { title: 'Overview' } })
  #
  # In Rails, `visualci_gallery(manifest, **options)` in a view returns it html_safe, and the engine serves
  # visualci_gallery.js (which sets window.VisualCIGallery) and visualci_gallery.css to Sprockets or Propshaft.
  module Gallery
    # A manifest that can't be read or shown, or options the contract refuses.
    class Error < StandardError; end

    # The folder holding the JS library's files, javascripts/visualci_gallery.js (the ES5 build, which sets
    # window.VisualCIGallery) and stylesheets/visualci_gallery.css, for an app without the asset pipeline to serve.
    ASSETS = File.expand_path('../../app/assets', __dir__)

    DEFAULT_TITLE = 'Screenshots'
    SEE_ALL_TEXT = 'See all screenshots'
    SIZES = %w[desktop phone].freeze
    THEMES = %w[light dark].freeze
    # The largest width or height (SPEC.md, "Validation"): the density maths stays exact in every language.
    MAX_SIZE = 1_000_000
    SIZE_LABEL = { 'desktop' => 'Desktop', 'phone' => 'Phone' }.freeze
    # The largest size in bytes or preload cap: a whole number every language holds exactly.
    MAX_CAP = 1_000_000_000_000
    # The preloader's caps when the site sets none (SPEC.md, "Options").
    PRELOAD_DEFAULTS = { 'fold' => 250, 'count' => 500, 'bytes' => 50_000_000, 'parallel' => 4 }.freeze

    # Whole-string matches, ASCII digits, and `.` matching line breaks too (/m), as SPEC.md says.
    EXTENSION = /\.(?:[pP][nN][gG]|[jJ][pP][eE]?[gG]|[wW][eE][bB][pP])\z/
    WIDTH_THEME = /\A([0-9]+)-(light|dark)(-2x)?\z/
    SCREEN_THEME = /\A(.+?)-(light|dark)(?:-([0-9]+))?(-2x)?\z/m
    ABSOLUTE = %r{\A[hH][tT][tT][pP][sS]?://[^\x00-\x20\x7f]+\z}
    CONTROL = /[\x00-\x20\x7f]/
    SCHEME = /\A[A-Za-z][A-Za-z0-9+.-]*:/
    ID = /\A[A-Za-z][A-Za-z0-9_-]*\z/
    UNSET = Object.new.freeze
    private_constant :UNSET

    module_function

    # The manifest at `url`, parsed. Raises Error, naming the URL, when it can't be read (a network error, a timeout,
    # a status other than 200, JSON that doesn't parse) after `attempts` tries.
    def fetch(url, timeout: 20, attempts: 3)
      last = nil
      attempts = [attempts.to_i, 1].max
      attempts.times do |i|
        begin
          response = get(URI(url), timeout)
          raise "HTTP #{response.code}" unless response.code == '200'

          return JSON.parse(response.body)
        rescue StandardError => e
          last = e
          sleep(i + 1) if i + 1 < attempts
        end
      end
      raise Error, "The screenshots gallery couldn't read #{url}: #{last.message}"
    end

    # A GET that follows up to 5 redirects, as browsers' fetch does.
    def get(uri, timeout, redirects = 5)
      response = Net::HTTP.start(uri.host, uri.port, use_ssl: uri.scheme == 'https',
                                                     open_timeout: timeout, read_timeout: timeout) do |http|
        http.request(Net::HTTP::Get.new(uri))
      end
      return response unless response.is_a?(Net::HTTPRedirection) && response['location'] && redirects.positive?

      get(uri + response['location'], timeout, redirects - 1)
    end

    # The gallery's HTML for a parsed manifest (a Hash, as JSON.parse gives it). Raises Error when the manifest or the
    # options are invalid or nothing in the manifest can be shown.
    def render(manifest, **options)
      Renderer.new(model(manifest, **options)).call
    end

    # The model (SPEC.md, "The model") as a Hash with the same keys as the fixtures' model.json.
    def model(manifest, title: UNSET, heading_level: nil, id: nil, screens: nil, order: nil, groups: nil,
              group_order: nil, credit: nil, layout: nil, theme_switch: nil, see_all: nil, preload: nil)
      check_manifest(manifest)
      # Options in the contract's order (SPEC.md, "Validation"): the first problem is the error.
      level = opt(heading_level, 'headingLevel') { |v| integral?(v) }
      title = title.equal?(UNSET) ? DEFAULT_TITLE : opt(title, 'title') { |v| v.is_a?(String) }
      id = opt(id, 'id') { |v| v.is_a?(String) && ID.match?(v) } || 'vg'
      screens_opt = texts(screens, 'screens', %w[title caption])
      groups_opt = group_options(groups)
      order = strings(order, 'order')
      group_order = strings(group_order, 'groupOrder')
      credit = opt(credit, 'credit') { |v| boolean?(v) }
      switch = opt(theme_switch, 'themeSwitch') { |v| boolean?(v) }
      layout = opt(layout, 'layout') { |v| %w[grid strip].include?(v.to_s) }&.to_s || 'grid'
      see_all = opt(see_all, 'seeAll') { |v| see_all?(v) }
      preload = opt(preload, 'preload') { |v| preload?(v) }
      model = {
        'layout' => layout,
        'themeSwitch' => layout == 'grid' && switch != false,
        'seeAll' => see_all && { 'href' => fetch_key(see_all, 'href'), 'text' => fetch_key(see_all, 'text') || SEE_ALL_TEXT },
        'title' => title,
        'label' => title || DEFAULT_TITLE,
        'headingLevel' => (level ? level.to_i : 2).clamp(1, 4),
        'id' => id,
        'credit' => credit.nil? ? true : credit,
        'preload' => preload_model(preload),
        'groups' => build_groups(manifest, screens_opt, groups_opt, order, group_order)
      }
      raise Error, 'the gallery manifest has no screenshots to show' if model['groups'].empty?

      model
    end

    # How a manifest name pairs (SPEC.md, "A shot's name"): key, theme (nil for both), size, 2x, CSS width.
    def parse_shot(name, width, height, size = nil)
      parts = name.sub(EXTENSION, '').split('/', -1)
      parts = [''] if parts.empty? # "".split gives [] in Ruby, [""] in JavaScript
      last = parts.pop
      folder = parts.join('/')
      sized = ->(w) { w ? (w.to_i < 768 ? 'phone' : 'desktop') : (size || (height > width ? 'phone' : 'desktop')) }
      if folder != '' && (m = WIDTH_THEME.match(last))
        return { key: folder, theme: m[2], size: sized.call(m[1]), x2: !m[3].nil?, css_width: m[1].to_i }
      end
      if (m = SCREEN_THEME.match(last))
        key = folder == '' ? m[1] : "#{folder}/#{m[1]}"
        return { key: key, theme: m[2], size: sized.call(m[3]), x2: !m[4].nil?, css_width: m[3]&.to_i }
      end
      { key: folder == '' ? last : "#{folder}/#{last}", theme: nil, size: sized.call(nil), x2: false, css_width: nil }
    end

    # `billing/free` → "Billing, free".
    def humanize(segments)
      text = segments.map { |s| s.gsub(/[-_]+/, ' ').gsub(/\A +| +\z/, '') }.join(', ')
      return text if text.empty?

      text[0].upcase + text[1..]
    end

    # A group's name as an id: ASCII lower case, runs of anything else as one hyphen.
    def slugify(name)
      slug = name.gsub(/[A-Z]/, &:downcase).gsub(/[^a-z0-9]+/, '-').gsub(/\A-+|-+\z/, '')
      slug.empty? ? 'group' : slug
    end

    # & < > " ' as entities, and nothing else.
    def escape(text)
      text.to_s.gsub('&', '&amp;').gsub('<', '&lt;').gsub('>', '&gt;').gsub('"', '&quot;').gsub("'", '&#39;')
    end

    def build_groups(manifest, screens_opt, groups_opt, order, group_order)
      slugs = {}
      groups = manifest['groups'].filter_map do |g|
        set = groups_opt[g['name']] || {}
        kept = pair(g['items'], set['size'])
        # A screen shows both themes at each of its sizes: one theme's image never stands in for the other's.
        kept.each do |key, variants|
          variants.each do |v|
            next if variants.any? { |o| o['size'] == v['size'] && o['theme'] != v['theme'] }

            other = v['theme'] == 'light' ? 'dark' : 'light'
            raise Error, "gallery screen #{key} in group #{g['name']} has a #{v['theme']} #{v['size']} screenshot but no #{other} one"
          end
        end
        next if kept.empty?

        prefix = common_folder(kept.map(&:first)).length
        list = kept.map do |key, variants|
          screen = screens_opt[key] || {}
          { 'key' => key, 'title' => screen['title'] || humanize(key.split('/', -1).drop(prefix)),
            'caption' => screen['caption'], 'variants' => variants }
        end
        list = list.each_with_index.sort_by { |sc, i| [rank(order, sc['key']), sc['key'], i] }.map(&:first)
        base = slugify(g['name'])
        slug = base
        n = 2
        while slugs[slug]
          slug = "#{base}-#{n}"
          n += 1
        end
        slugs[slug] = true
        { 'name' => g['name'], 'title' => set['title'] || g['title'] || g['name'],
          'slug' => slug, 'fit' => set['fit'] || 'cover', 'sizes' => SIZES.select { |s| list.any? { |sc| sc['variants'].any? { |v| v['size'] == s } } },
          'screens' => list }
      end
      groups.each_with_index.sort_by { |g, i| [rank(group_order, g['name']), i] }.map(&:first)
    end

    # [key, variants] for each screen with something to show, in manifest order.
    def pair(items, size = nil)
      screens = {}
      items.each do |item|
        width = item['width'].to_i
        height = item['height'].to_i
        shot = parse_shot(item['name'], width, height, size)
        variants = (screens[shot[:key]] ||= {})
        (shot[:theme] ? [shot[:theme]] : THEMES).each do |theme|
          v = (variants["#{shot[:size]}-#{theme}"] ||= { 'size' => shot[:size], 'theme' => theme, 'url' => '',
                                                         'url2x' => nil, 'width' => 0, 'height' => 0,
                                                         'bytes' => nil, 'bytes2x' => nil, 'thumb' => nil })
          if shot[:x2]
            if v['url2x'].nil?
              v['url2x'] = item['url']
              v['bytes2x'] = item['bytes']&.to_i
            end
          elsif v['url'] == ''
            w = shot[:css_width]
            scaled = !w.nil? && width > w
            v['url'] = item['url']
            v['width'] = scaled ? w : width
            v['height'] = scaled ? (2 * height * w + width) / (2 * width) : height
            v['bytes'] = item['bytes']&.to_i
            if (t = item['thumb'])
              v['thumb'] = { 'url' => t['url'], 'width' => t['width'].to_i, 'height' => t['height'].to_i,
                             'bytes' => t['bytes']&.to_i }
            end
          end
        end
      end
      screens.filter_map do |key, variants|
        list = variants.values.reject { |v| v['url'] == '' }
                       .sort_by { |v| [SIZES.index(v['size']), THEMES.index(v['theme'])] }
        [key, list] unless list.empty?
      end
    end

    def common_folder(keys)
      folders = keys.map { |k| k.split('/', -1)[0...-1] }
      folders.drop(1).reduce(folders.first) do |common, f|
        i = 0
        i += 1 while i < common.length && i < f.length && common[i] == f[i]
        common.take(i)
      end
    end

    def rank(list, key)
      list.index(key) || list.length
    end

    def check_manifest(manifest)
      raise Error, 'not a gallery manifest: it has no groups' unless manifest.is_a?(Hash) && manifest['groups'].is_a?(Array)

      manifest['groups'].each_with_index do |g, i|
        raise Error, "gallery manifest group #{i} has no name" unless g.is_a?(Hash) && g['name'].is_a?(String) && g['name'] != ''

        name = g['name']
        raise Error, "gallery manifest group #{name}: its title isn't a string" unless g['title'].nil? || g['title'].is_a?(String)
        raise Error, "gallery manifest group #{name} has no items" unless g['items'].is_a?(Array)

        g['items'].each_with_index do |item, j|
          where = "gallery manifest group #{name}, item #{j}"
          raise Error, "#{where} has no name" unless item.is_a?(Hash) && item['name'].is_a?(String) && item['name'] != ''
          unless item['url'].is_a?(String) && ABSOLUTE.match?(item['url'])
            raise Error, "#{where} (#{item['name']}): its url isn't an http(s) URL"
          end
          unless positive_integral?(item['width']) && positive_integral?(item['height'])
            raise Error, "#{where} (#{item['name']}): its width and height aren't whole numbers from 1 to #{MAX_SIZE}"
          end
          raise Error, "#{where} (#{item['name']}): its bytes isn't a whole number" unless item['bytes'].nil? || bytes?(item['bytes'])
          unless item['thumb'].nil? || thumb?(item['thumb'])
            raise Error, "#{where} (#{item['name']}): its thumb needs an http(s) url, a width and a height"
          end
        end
      end
    end

    # An integer, or a float with no fraction (JSON can't tell 1440 from 1440.0 in JavaScript).
    # An integer as JSON has it, and as JavaScript reads it: one past a double's range is Infinity there, so not one.
    def integral?(value)
      (value.is_a?(Integer) && value.to_f.finite?) || (value.is_a?(Float) && value.finite? && value == value.floor)
    end

    def positive_integral?(value)
      integral?(value) && value.positive? && value <= MAX_SIZE
    end

    # A size in bytes: a whole number from 0 to 10^12.
    def bytes?(value)
      integral?(value) && value >= 0 && value <= MAX_CAP
    end

    def thumb?(value)
      value.is_a?(Hash) && value['url'].is_a?(String) && ABSOLUTE.match?(value['url']) &&
        positive_integral?(value['width']) && positive_integral?(value['height']) &&
        (value['bytes'].nil? || bytes?(value['bytes']))
    end

    # preload: true, false, or {fold:, count:, bytes:, parallel:} (string or symbol keys), each nil or a whole number.
    def preload?(value)
      return true if boolean?(value)

      value.is_a?(Hash) && value.all? do |k, x|
        k = k.to_s
        PRELOAD_DEFAULTS.key?(k) &&
          (x.nil? || (integral?(x) && x >= (k == 'parallel' ? 1 : 0) && x <= (k == 'parallel' ? 8 : MAX_CAP)))
      end
    end

    # nil: preloading with the defaults. "off": none. Else every cap, filled in from the defaults.
    def preload_model(value)
      return nil if value.nil? || value == true
      return 'off' if value == false

      PRELOAD_DEFAULTS.to_h { |k, d| [k, fetch_key(value, k)&.to_i || d] }
    end

    def boolean?(value)
      [true, false].include?(value)
    end

    def opt(value, name)
      return nil if value.nil?
      raise Error, "gallery option #{name} is invalid" unless yield(value)

      value
    end

    def strings(value, name)
      opt(value, name) { |v| v.is_a?(Array) && v.all?(String) } || []
    end

    # {"key" => {"title" => …, "caption" => …}} with string keys, values nil or strings.
    GROUP_VALUES = { 'size' => SIZES, 'fit' => %w[cover contain] }.freeze

    # groups: {name => {title, size, fit}}; size and fit take their words as strings or symbols.
    def group_options(value)
      opt(value, 'groups') do |v|
        v.is_a?(Hash) && v.values.all? do |entry|
          entry.is_a?(Hash) && entry.all? do |k, x|
            k = k.to_s
            (k == 'title' && (x.nil? || x.is_a?(String))) ||
              (GROUP_VALUES.key?(k) && (x.nil? || ((x.is_a?(String) || x.is_a?(Symbol)) && GROUP_VALUES[k].include?(x.to_s))))
          end
        end
      end.to_h { |k, entry| [k.to_s, entry.to_h { |ek, ev| [ek.to_s, ev.is_a?(Symbol) ? ev.to_s : ev] }] }
    end

    def texts(value, name, keys)
      opt(value, name) do |v|
        v.is_a?(Hash) && v.values.all? do |entry|
          entry.is_a?(Hash) && entry.all? { |k, x| keys.include?(k.to_s) && (x.nil? || x.is_a?(String)) }
        end
      end.to_h { |k, entry| [k.to_s, entry.to_h { |ek, ev| [ek.to_s, ev] }] }
    end

    def fetch_key(hash, key)
      hash.key?(key) ? hash[key] : hash[key.to_sym]
    end

    def see_all?(value)
      return false unless value.is_a?(Hash)

      href = fetch_key(value, 'href')
      text = fetch_key(value, 'text')
      href.is_a?(String) && safe_href?(href) && (text.nil? || text.is_a?(String))
    end

    def safe_href?(value)
      ABSOLUTE.match?(value) || (value != '' && !CONTROL.match?(value) && !SCHEME.match?(value))
    end

    private_class_method :build_groups, :get, :pair, :common_folder, :rank, :check_manifest, :integral?,
                         :positive_integral?, :bytes?, :thumb?, :preload?, :preload_model, :boolean?, :opt, :strings, :texts, :fetch_key, :see_all?, :safe_href?
  end
end

require_relative 'gallery/renderer'
require_relative 'gallery/engine' if defined?(Rails::Engine)
