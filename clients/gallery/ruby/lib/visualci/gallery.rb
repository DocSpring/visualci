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
  #   manifest = VisualCI::Gallery.fetch('https://app.visualci.com/g/acme/web/gallery.json')   # raises when it can't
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

    # The gallery's own words (SPEC.md, "Text"). `{title}` in `open` is the screen's title; `{link}` in `credit` is
    # the link to VisualCI. `label` is the default title, and the gallery's name when its title is nil. `and` joins
    # the values in an image's alt text.
    TEXT_DEFAULTS = {
      'label' => 'Screenshots', 'open' => '{title}: view full size', 'previous' => 'Previous screen',
      'next' => 'Next screen', 'close' => 'Close', 'back' => 'Scroll back', 'forward' => 'Scroll forward',
      'credit' => 'Screenshots by {link}', 'and' => ' and ', 'search' => 'Search screens', 'empty' => 'No screens match',
      'new' => 'New', 'change' => 'New in {title}: see what changed', 'version' => 'Version', 'latest' => 'Latest'
    }.freeze
    SEE_ALL_TEXT = 'See all screenshots'
    # The search box's default threshold: shown once the gallery has this many screens (SPEC.md, "Options").
    SEARCH_FROM = 40
    # The New badge's default window, in days.
    NEW_DAYS = 30
    # The largest width or height (SPEC.md, "Validation"): the density maths stays exact in every language.
    MAX_SIZE = 1_000_000
    # The largest size in bytes or preload cap: a whole number every language holds exactly.
    MAX_CAP = 1_000_000_000_000
    # The preloader's caps when the site sets none (SPEC.md, "Options").
    PRELOAD_DEFAULTS = { 'fold' => 250, 'count' => 500, 'bytes' => 50_000_000, 'parallel' => 4 }.freeze
    # The two built-in dimensions (SPEC.md, "Dimensions"), as the model has them.
    DEFAULT_DIMENSIONS = [
      { 'key' => 'theme', 'label' => 'Theme', 'missing' => 'error',
        'values' => [{ 'key' => 'light', 'label' => 'Light', 'below' => nil, 'shape' => nil },
                     { 'key' => 'dark', 'label' => 'Dark', 'below' => nil, 'shape' => nil }] },
      { 'key' => 'size', 'label' => 'Screen size', 'missing' => 'hide',
        'values' => [{ 'key' => 'desktop', 'label' => 'Desktop', 'below' => nil, 'shape' => nil },
                     { 'key' => 'phone', 'label' => 'Phone', 'below' => 768, 'shape' => nil }] }
    ].map { |d| d.merge('values' => d['values'].map(&:freeze).freeze).freeze }.freeze
    MISSING = %w[error hide first].freeze

    # Whole-string matches, ASCII digits only, so every language's regex engine agrees (SPEC.md, "A shot's name").
    EXTENSION = /\.(?:[pP][nN][gG]|[jJ][pP][eE]?[gG]|[wW][eE][bB][pP])\z/
    KEY = /\A[a-z0-9]+(-[a-z0-9]+)*\z/
    DIGITS = /\A[0-9]+\z/
    ABSOLUTE = %r{\A[hH][tT][tT][pP][sS]?://[^\x00-\x20\x7f]+\z}
    CONTROL = /[\x00-\x20\x7f]/
    SCHEME = /\A[A-Za-z][A-Za-z0-9+.-]*:/
    ID = /\A[A-Za-z][A-Za-z0-9_-]*\z/
    UNSET = Object.new.freeze
    private_constant :UNSET
    # The options' names in the contract's spelling (SPEC.md, "Options"), by their Ruby keyword: what the Version
    # switch carries to the browser.
    OPTION_NAMES = {
      title: 'title', heading_level: 'headingLevel', id: 'id', dimensions: 'dimensions', screens: 'screens',
      order: 'order', groups: 'groups', group_order: 'groupOrder', credit: 'credit', layout: 'layout',
      theme_switch: 'themeSwitch', see_all: 'seeAll', preload: 'preload', deep_links: 'deepLinks', text: 'text',
      search: 'search', zoom: 'zoom', wrap: 'wrap', transition: 'transition',
      transition_duration: 'transitionDuration', new_badges: 'newBadges', versions: 'versions'
    }.freeze
    private_constant :OPTION_NAMES

    module_function

    # The manifest at `url`, parsed. Raises Error, naming the URL, when it can't be read (a network error, a timeout,
    # a status other than 200, JSON that doesn't parse) after `attempts` tries. With `ref` (a version's label or key,
    # `'v2.0.0'`), that version's manifest, for a page that always shows that release (SPEC.md, "Pinning a version").
    def fetch(url, ref: nil, timeout: 20, attempts: 3)
      url = manifest_url(url, ref)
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

    # The manifest to read: `url`, or with `ref`, that version's (`…/<project>/gallery@<key>.json`). The key is the server's:
    # ASCII lower case, each run of anything else one hyphen, none at either end. Raises Error when `ref` isn't a
    # string, its key is empty or `latest`, or `url` doesn't end in `.json`.
    def manifest_url(url, ref = nil)
      return url if ref.nil?

      key = ref.is_a?(String) ? ref.gsub(/[A-Z]/, &:downcase).gsub(/[^a-z0-9]+/, '-').gsub(/\A-+|-+\z/, '') : ''
      raise Error, 'gallery option ref is invalid' if key.empty? || key == 'latest' || !url.is_a?(String) || !url.end_with?('.json')

      "#{url.delete_suffix('.json')}@#{key}.json"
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
    def model(manifest, title: UNSET, heading_level: nil, id: nil, dimensions: nil, screens: nil, order: nil,
              groups: nil, group_order: nil, credit: nil, layout: nil, theme_switch: nil, see_all: nil, preload: nil,
              deep_links: nil, text: nil, search: nil, zoom: nil, wrap: nil, transition: nil, transition_duration: nil,
              new_badges: nil, versions: nil)
      check_manifest(manifest)
      # The options as given, for the Version switch: those set, and a nil title.
      given_options = OPTION_NAMES.filter_map do |name, contract|
        value = binding.local_variable_get(name)
        [contract, value] unless value.equal?(UNSET) || (value.nil? && name != :title)
      end.to_h
      # Options in the contract's order (SPEC.md, "Validation"): the first problem is the error.
      level = opt(heading_level, 'headingLevel') { |v| integral?(v) }
      title = opt(title, 'title') { |v| v.is_a?(String) } unless title.equal?(UNSET)
      id = opt(id, 'id') { |v| v.is_a?(String) && ID.match?(v) } || 'vg'
      given = opt(dimensions, 'dimensions') { |v| dimensions?(v) }
      dims = resolve_dimensions(given && given.map { |d| dimension_entry(d) })
      size_values = dims.find { |d| d['key'] == 'size' }['values']
      screens_opt = texts(screens, 'screens', %w[title caption])
      groups_opt = group_options(groups, size_values.map { |v| v['key'] })
      order = strings(order, 'order')
      group_order = strings(group_order, 'groupOrder')
      credit = opt(credit, 'credit') { |v| boolean?(v) }
      switch = opt(theme_switch, 'themeSwitch') { |v| boolean?(v) }
      layout = opt(layout, 'layout') { |v| %w[grid strip].include?(v.to_s) }&.to_s || 'grid'
      see_all = opt(see_all, 'seeAll') { |v| see_all?(v) }
      preload = opt(preload, 'preload') { |v| preload?(v) }
      deep_links = opt(deep_links, 'deepLinks') { |v| boolean?(v) }
      text = text_model(opt(text, 'text') { |v| text?(v) })
      search = opt(search, 'search') { |v| boolean?(v) || (integral?(v) && v >= 0 && v <= MAX_SIZE) }
      search = SEARCH_FROM if search.nil?
      zoom = opt(zoom, 'zoom') { |v| boolean?(v) }
      wrap = opt(wrap, 'wrap') { |v| boolean?(v) }
      kinds, durations = transition_model(transition, transition_duration)
      new_badges = opt(new_badges, 'newBadges') { |v| boolean?(v) || (integral?(v) && v >= 1 && v <= 3650) }
      versions = opt(versions, 'versions') { |v| boolean?(v) }
      title = text['label'] if title.equal?(UNSET)
      built = build_groups(manifest, dims, screens_opt, groups_opt, order, group_order)
      raise Error, 'the gallery manifest has no screenshots to show' if built.empty?

      screen_count = built.sum { |g| g['screens'].length }

      {
        'layout' => layout,
        'themeSwitch' => layout == 'grid' && switch != false,
        'seeAll' => see_all && { 'href' => fetch_key(see_all, 'href'), 'text' => fetch_key(see_all, 'text') || SEE_ALL_TEXT },
        'title' => title,
        'label' => title || text['label'],
        'headingLevel' => (level ? level.to_i : 2).clamp(1, 4),
        'id' => id,
        'credit' => credit.nil? ? false : credit,
        'preload' => preload_model(preload),
        'deepLinks' => deep_links.nil? ? false : deep_links,
        'text' => text,
        'search' => layout == 'grid' && (search == true || (search != false && screen_count >= search)),
        'zoom' => zoom.nil? ? true : zoom,
        'wrap' => wrap.nil? ? true : wrap,
        'transition' => kinds,
        'transitionDuration' => durations,
        'newBadges' => if new_badges.nil? || new_badges == false then nil
                       elsif new_badges == true then NEW_DAYS
                       else new_badges.to_i
                       end,
        'dimensions' => with_shapes(dims, built),
        'groups' => built,
        'versions' => versions_model(manifest, given_options, versions == true && layout == 'grid')
      }
    end

    # The Version switch's model (SPEC.md, "The model"): the listed versions, the one shown and Latest's manifest.
    def versions_model(manifest, given_options, on)
      listed = manifest['versions'] || []
      return nil if !on || listed.empty?

      list = listed.map { |v| { 'key' => v['key'], 'label' => v['label'], 'manifest' => v['manifest'] } }
      key = manifest['version'].is_a?(Hash) ? manifest['version']['key'] : nil
      first = list[0]
      {
        'current' => key.is_a?(String) && list.any? { |v| v['key'] == key } ? key : 'latest',
        'latest' => "#{first['manifest'].delete_suffix("@#{first['key']}.json")}.json",
        'options' => canonical_json(given_options),
        'list' => list
      }
    end

    # JSON with every object's keys sorted by code point and no white space, strings escaping only `"`, `\` and
    # U+0000 to U+001F, numbers as integers: the same bytes in every language (SPEC.md, "The model").
    def canonical_json(value)
      case value
      when Hash
        pairs = value.map { |k, v| [k.to_s, v] }.sort_by(&:first) # UTF-8 bytes sort as code points
        "{#{pairs.map { |k, v| "#{json_string(k)}:#{canonical_json(v)}" }.join(',')}}"
      when Array then "[#{value.map { |v| canonical_json(v) }.join(',')}]"
      when String, Symbol then json_string(value.to_s)
      when Float then value.finite? && value == value.floor ? value.to_i.to_s : value.to_s
      when nil then 'null'
      else value.to_s
      end
    end

    JSON_ESCAPES = { '"' => '\\"', '\\' => '\\\\', "\b" => '\\b', "\t" => '\\t', "\n" => '\\n', "\f" => '\\f',
                     "\r" => '\\r' }.freeze
    private_constant :JSON_ESCAPES

    def json_string(text)
      %("#{text.gsub(/["\\\x00-\x1f]/) { |c| JSON_ESCAPES[c] || format('\\u%04x', c.ord) }}")
    end

    # How a manifest name pairs (SPEC.md, "A shot's name"): trailing `-`-separated tokens that are value keys, a CSS
    # width and `2x` are peeled off the end, and the rest is the screen's key. `values` has the value the name gives
    # by dimension key; a dimension it gives none of stands for every value.
    def parse_shot(name, dimensions = DEFAULT_DIMENSIONS)
      base = name.sub(EXTENSION, '')
      parts = base.split('/', -1)
      parts = [''] if parts.empty? # "".split gives [] in Ruby, [""] in JavaScript
      last = parts.pop
      folder = parts.join('/')
      owner = {}
      dimensions.each { |d| d['values'].each { |v| owner[v['key']] = d['key'] } }
      tokens = last.split('-', -1)
      tokens = [''] if tokens.empty?
      x2 = false
      if tokens.last == '2x'
        tokens.pop
        x2 = true
      end
      values = {}
      css_width = nil
      named = false
      loop do
        peeled = false
        tokens.length.downto(1) do |n|
          dim = owner[tokens.last(n).join('-')]
          next if dim.nil? || values.key?(dim)

          values[dim] = tokens.last(n).join('-')
          tokens.pop(n)
          named = peeled = true
          break
        end
        next if peeled

        if css_width.nil? && !tokens.empty? && DIGITS.match?(tokens.last)
          css_width = tokens.pop.to_i
          next
        end
        break
      end
      # `<screen>/<width>` (the last part only a width, under a folder) pairs by its folder.
      width_only = !css_width.nil? && tokens.empty? && folder != ''
      return { key: base, values: {}, x2: false, css_width: nil } if (!named && !width_only) || (tokens.empty? && folder == '')

      rest = tokens.join('-')
      key = if tokens.empty? then folder
            elsif folder == '' then rest
            else "#{folder}/#{rest}"
            end
      { key: key, values: values, x2: x2, css_width: css_width }
    end

    # A shot's size: the one its name gives, else the one its CSS width falls under, else the group's, else by the
    # image's shape.
    def size_of(shot, sizes, width, height, group_size)
      return shot[:values]['size'] if shot[:values].key?('size')

      open = sizes.find { |v| v['below'].nil? }['key']
      bounded = sizes.each_with_index.reject { |v, _| v['below'].nil? }.sort_by { |v, i| [v['below'], i] }.map(&:first)
      w = shot[:css_width]
      return bounded.find { |v| w < v['below'] }&.dig('key') || open unless w.nil?
      return group_size unless group_size.nil?

      height > width && !bounded.empty? ? bounded[0]['key'] : open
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

    def build_groups(manifest, dims, screens_opt, groups_opt, order, group_order)
      slugs = {}
      size_values = dims.find { |d| d['key'] == 'size' }['values']
      groups = manifest['groups'].filter_map do |g|
        set = groups_opt[g['name']] || {}
        shots = g['items'].map do |item|
          shot = parse_shot(item['name'], dims)
          size = size_of(shot, size_values, item['width'].to_i, item['height'].to_i, set['size'])
          [item, shot.merge(values: shot[:values].merge('size' => size))]
        end
        # The group's values of each dimension: those its items name, else the dimension's first.
        named = dims.to_h do |d|
          keys = d['values'].map { |v| v['key'] }.select { |k| shots.any? { |_, shot| shot[:values][d['key']] == k } }
          [d['key'], keys.empty? ? [d['values'][0]['key']] : keys]
        end
        screens = {}
        sinces = {}
        # The snapshot pages of the items with each screen's newest since so far: the first that has one wins a tie.
        changes = {}
        shots.each do |item, shot|
          variants = (screens[shot[:key]] ||= {})
          # Compared by code point (UTF-8 bytes order the same way): VisualCI writes every time in one RFC 3339 form.
          since = item['since'].is_a?(String) && item['since'] != '' ? item['since'] : nil
          was = sinces[shot[:key]]
          snapshot = item['snapshot'].is_a?(String) && ABSOLUTE.match?(item['snapshot']) ? item['snapshot'] : nil
          if !since.nil? && (was.nil? || since > was)
            sinces[shot[:key]] = since
            changes[shot[:key]] = snapshot
          elsif !since.nil? && since == was && changes[shot[:key]].nil?
            changes[shot[:key]] = snapshot
          end
          combinations(dims) { |d| shot[:values].key?(d['key']) ? [shot[:values][d['key']]] : named[d['key']] }.each do |values|
            vid = dims.map { |d| values[d['key']] }.join('.')
            v = (variants[vid] ||= { 'values' => values, 'url' => '', 'url2x' => nil, 'width' => 0, 'height' => 0,
                                     'bytes' => nil, 'bytes2x' => nil, 'thumb' => nil })
            if shot[:x2]
              if v['url2x'].nil?
                v['url2x'] = item['url']
                v['bytes2x'] = item['bytes']&.to_i
              end
            elsif v['url'] == ''
              # An image wider than the width its name gives was taken at a higher density: shown at the name's
              # width, its height rounded half up in integers (the same in every language).
              width = item['width'].to_i
              height = item['height'].to_i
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
        rank_of = ->(v) { dims.map { |d| d['values'].index { |x| x['key'] == v['values'][d['key']] } } }
        # The screens that have something to show; titles are made from these keys only.
        kept = screens.filter_map do |key, variants|
          list = variants.values.reject { |v| v['url'] == '' }.sort_by(&rank_of)
          [key, list] unless list.empty?
        end
        next if kept.empty?

        values = values_of(dims, kept.flat_map(&:last))
        # Every combination a screen should have: the group's values of each "error" dimension, the screen's own of
        # the rest. One theme's picture never stands in for another's.
        kept.each do |key, variants|
          own = values_of(dims, variants)
          have = variants.to_h { |v| [dims.map { |d| v['values'][d['key']] }.join('.'), true] }
          combinations(dims) { |d| d['missing'] == 'error' ? values[d['key']] : own[d['key']] }.each do |combo|
            keys = dims.map { |d| combo[d['key']] }
            raise Error, "gallery screen #{key} in group #{g['name']} has no #{keys.join(' ')} screenshot" unless have[keys.join('.')]
          end
        end

        prefix = common_folder(kept.map(&:first)).length
        list = kept.map do |key, variants|
          screen = screens_opt[key] || {}
          { 'key' => key, 'title' => screen['title'] || humanize(key.split('/', -1).drop(prefix)),
            'caption' => screen['caption'], 'since' => sinces[key], 'change' => changes[key],
            'variants' => variants }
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
          'slug' => slug, 'fit' => set['fit'] || 'cover', 'values' => values, 'screens' => list }
      end
      groups.each_with_index.sort_by { |g, i| [rank(group_order, g['name']), i] }.map(&:first)
    end

    # Every combination of one value per dimension, the first dimension varying slowest, each in the order the block
    # gives.
    def combinations(dims, &values_for)
      dims.reduce([{}]) { |out, d| out.flat_map { |c| values_for.call(d).map { |k| c.merge(d['key'] => k) } } }
    end

    # The value keys some of `variants` have, per dimension, in each dimension's order.
    def values_of(dims, variants)
      dims.to_h do |d|
        [d['key'], d['values'].map { |v| v['key'] }.select { |k| variants.any? { |v| v['values'][d['key']] == k } }]
      end
    end

    # Each size value's shape: portrait when more of its variants are taller than wide than aren't.
    def with_shapes(dims, groups)
      variants = groups.flat_map { |g| g['screens'].flat_map { |sc| sc['variants'] } }
      dims.map do |d|
        next d unless d['key'] == 'size'

        d.merge('values' => d['values'].map do |v|
          at = variants.select { |x| x['values']['size'] == v['key'] }
          tall = at.count { |x| x['height'] > x['width'] }
          v.merge('shape' => tall > at.length - tall ? 'portrait' : 'landscape')
        end)
      end
    end

    # A dimension entry or value with string keys (a Ruby caller may use symbols), and its key and missing as strings.
    def dimension_entry(entry)
      return entry unless entry.is_a?(Hash)

      entry = entry.to_h { |k, x| [k.to_s, x] }
      %w[key missing].each { |k| entry[k] = entry[k].to_s if entry[k].is_a?(Symbol) }
      entry['values'] = entry['values'].map { |v| dimension_entry(v) } if entry['values'].is_a?(Array)
      entry
    end

    # The `dimensions` option's shape (SPEC.md, "Validation").
    def dimensions?(list)
      return false unless list.is_a?(Array)

      list = list.map { |d| dimension_entry(d) }
      keys = {}
      value_keys = {}
      # Not only digits (a width), and not ending in "2x" (a name's last "2x" marks a high-density copy).
      value_key = ->(k) { k.is_a?(String) && KEY.match?(k) && !DIGITS.match?(k) && !/(\A|-)2x\z/.match?(k) }
      list.each do |d|
        return false unless d.is_a?(Hash) && d.keys.all? { |k| %w[key label missing values].include?(k) }
        return false unless d['key'].is_a?(String) && KEY.match?(d['key']) && !keys[d['key']]

        keys[d['key']] = true
        built_in = %w[theme size].include?(d['key'])
        return false unless d['label'].nil? || d['label'].is_a?(String)
        return false unless d['missing'].nil? || MISSING.include?(d['missing'])

        if d['values'].nil?
          return false unless built_in

          next
        end
        return false unless d['values'].is_a?(Array) && !d['values'].empty?

        d['values'].each do |v|
          return false unless v.is_a?(Hash) && v.keys.all? { |k| %w[key label below].include?(k) }
          return false unless value_key.call(v['key']) && !value_keys[v['key']]

          value_keys[v['key']] = true
          return false unless v['label'].nil? || v['label'].is_a?(String)
          return false unless v['below'].nil? || (d['key'] == 'size' && positive_integral?(v['below']))
        end
        return false if d['key'] == 'size' && d['values'].none? { |v| v['below'].nil? }
      end
      # The built-in values a dimension doesn't replace still count.
      DEFAULT_DIMENSIONS.each do |d|
        next if list.any? { |x| x['key'] == d['key'] && x['values'].is_a?(Array) }

        d['values'].each do |v|
          return false if value_keys[v['key']]

          value_keys[v['key']] = true
        end
      end
      true
    end

    # The built-in dimensions with the option's changes, then the option's own.
    def resolve_dimensions(given)
      given ||= []
      resolve = lambda do |d, base|
        { 'key' => d['key'],
          'label' => d['label'] || base&.dig('label') || d['key'],
          'missing' => d['missing'] || base&.dig('missing') || 'first',
          'values' => if d['values']
                        d['values'].map do |v|
                          { 'key' => v['key'], 'label' => v['label'] || v['key'], 'below' => v['below']&.to_i, 'shape' => nil }
                        end
                      else
                        base['values'].map(&:dup)
                      end }
      end
      out = DEFAULT_DIMENSIONS.map do |base|
        d = given.find { |x| x['key'] == base['key'] }
        d ? resolve.call(d, base) : base.merge('values' => base['values'].map(&:dup))
      end
      given.each { |d| out << resolve.call(d, nil) unless DEFAULT_DIMENSIONS.any? { |base| base['key'] == d['key'] } }
      out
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
      raise Error, "the gallery manifest's versions are invalid" unless versions?(manifest['versions'], manifest['version'])
    end

    # The manifest's `versions` and `version` (SPEC.md, "Validation"): each listed version with a key no other has
    # (not `latest`), a label and its own manifest's URL; `version` with a key that's nil or a string.
    def versions?(versions, version)
      seen = {}
      (versions.nil? || (versions.is_a?(Array) && versions.all? do |v|
        next false unless v.is_a?(Hash) && v['key'].is_a?(String) && KEY.match?(v['key']) && v['key'] != 'latest'
        next false if seen[v['key']]

        seen[v['key']] = true
        v['label'].is_a?(String) && v['label'] != '' && v['manifest'].is_a?(String) &&
          ABSOLUTE.match?(v['manifest']) && v['manifest'].end_with?("@#{v['key']}.json")
      end)) && (version.nil? || (version.is_a?(Hash) && (version['key'].nil? || version['key'].is_a?(String))))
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

    # text: a hash with only TEXT_DEFAULTS' keys (string or symbol), each nil or a string.
    def text?(value)
      value.is_a?(Hash) && value.all? { |k, x| (k.is_a?(String) || k.is_a?(Symbol)) && TEXT_DEFAULTS.key?(k.to_s) && (x.nil? || x.is_a?(String)) }
    end

    # Every key of Text, filled in from the defaults.
    def text_model(value)
      TEXT_DEFAULTS.to_h { |k, d| [k, (value && fetch_key(value, k)) || d] }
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

    # groups: {name => {title, size, fit}}; size (one of `sizes`) and fit take their words as strings or symbols.
    def group_options(value, sizes)
      words = { 'size' => sizes, 'fit' => %w[cover contain] }
      opt(value, 'groups') do |v|
        v.is_a?(Hash) && v.values.all? do |entry|
          entry.is_a?(Hash) && entry.all? do |k, x|
            k = k.to_s
            (k == 'title' && (x.nil? || x.is_a?(String))) ||
              (words.key?(k) && (x.nil? || ((x.is_a?(String) || x.is_a?(Symbol)) && words[k].include?(x.to_s))))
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

    private_class_method :build_groups, :get, :size_of, :combinations, :values_of, :with_shapes, :dimension_entry,
                         :dimensions?, :resolve_dimensions, :common_folder, :rank, :check_manifest, :integral?,
                         :positive_integral?, :bytes?, :thumb?, :preload?, :preload_model, :text?, :text_model, :boolean?, :opt, :strings, :texts, :fetch_key, :see_all?, :safe_href?, :versions?, :versions_model,
                         :canonical_json, :json_string
  end
end

require_relative 'gallery/renderer'
require_relative 'gallery/transition'
require_relative 'gallery/screenshot'
require_relative 'gallery/engine' if defined?(Rails::Engine)
