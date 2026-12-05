# frozen_string_literal: true

module VisualCI
  # One screenshot from the gallery's manifest, for a page or a README: an <img>, or a <picture> that shows the dark
  # shot when the reader's setting is dark (SPEC.md, "A single screenshot"). A port of the JS library's screenshot.ts.
  #
  #   VisualCI::Gallery.screenshot(manifest, screen: 'overview', link: true)
  #   VisualCI::Gallery.screenshot_markdown(manifest, screen: 'overview')
  module Gallery
    SPACES = /[\t\n\r ]+/
    PUNCTUATION = /[!-\/:-@\[-`{-~]/
    URL_SPECIAL = /[\\()&]/

    module_function

    # One screenshot as HTML: an <img>, or a <picture> with the dark shot for readers whose setting is dark. Options:
    # screen (its key, required), group, theme, size, alt, link, thumb, loading, and the gallery's dimensions and
    # groups. Raises Error when the manifest or the options are invalid, or the screen has no shot for what's asked.
    def screenshot(manifest, **options)
      picture_html(shown(manifest, **options))
    end

    # One screenshot for a README: Markdown's ![alt](url), linked with link: true, or the HTML <picture> when it has a
    # dark shot. The same options as screenshot.
    def screenshot_markdown(manifest, **options)
      s = shown(manifest, **options)
      return picture_html(s) if s[:dark]

      alt = s[:alt].gsub(PUNCTUATION) { |c| "\\#{c}" }
      image = "![#{alt}](#{markdown_url(s[:light][:src])})"
      "#{s[:link] ? "[#{image}](#{markdown_url(s[:href])})" : image}\n"
    end

    def markdown_url(url) = url.gsub(URL_SPECIAL) { |c| "\\#{c}" }

    def shot_option(value, name)
      return nil if value.nil?
      raise Error, "screenshot option #{name} is invalid" unless yield(value)

      value
    end

    # The screen's items in its group. When every one is a 2x shot, a 1x copy of each follows them: the 2x shots at
    # half their size. Otherwise the screen is the gallery's, 2x shots only as 2x copies.
    def screen_items(group, screen, dims)
      items = group['items'].select { |item| parse_shot(item['name'], dims)[:key] == screen }
      return items unless items.all? { |item| parse_shot(item['name'], dims)[:x2] }

      items + items.map do |item|
        # Whole numbers, checked with the manifest, though JSON may write them as 2880.0.
        w = item['width'].to_i
        width = (w + 1) / 2
        height = ((2 * item['height'].to_i * width) + w) / (2 * w)
        { 'name' => item['name'].sub(EXTENSION, '').sub(/-2x\z/, ''), 'url' => item['url'], 'width' => width,
          'height' => height, 'thumb' => item['thumb'] }
      end
    end

    def pick(variant, thumb)
      if thumb
        t = variant['thumb']
        return { src: t['url'], src2x: nil, width: t['width'], height: t['height'] }
      end
      src2x = variant['url2x'] unless variant['url2x'].nil? || variant['url2x'] == variant['url']
      { src: variant['url'], src2x: src2x, width: variant['width'], height: variant['height'] }
    end

    def shown(manifest, screen: nil, group: nil, theme: nil, size: nil, alt: nil, link: nil, thumb: nil, loading: nil,
              dimensions: nil, groups: nil)
      check_manifest(manifest)
      given = opt(dimensions, 'dimensions') { |v| dimensions?(v) }
      dims = resolve_dimensions(given && given.map { |d| dimension_entry(d) })
      keys = ->(dim) { dims.find { |d| d['key'] == dim }['values'].map { |v| v['key'] } }
      screen = screen.to_s if screen.is_a?(Symbol)
      raise Error, 'screenshot option screen is required' unless screen.is_a?(String) && !screen.empty?

      group = group.to_s if group.is_a?(Symbol)
      theme = theme.to_s if theme.is_a?(Symbol)
      size = size.to_s if size.is_a?(Symbol)
      loading = loading.to_s if loading.is_a?(Symbol)
      shot_option(group, 'group') { |v| v.is_a?(String) }
      shot_option(theme, 'theme') { |v| v.is_a?(String) && keys.call('theme').include?(v) }
      shot_option(size, 'size') { |v| v.is_a?(String) && keys.call('size').include?(v) }
      shot_option(alt, 'alt') { |v| v.is_a?(String) }
      shot_option(link, 'link') { |v| boolean?(v) }
      shot_option(thumb, 'thumb') { |v| boolean?(v) }
      shot_option(loading, 'loading') { |v| %w[lazy eager].include?(v) }
      has = ->(g) { g['items'].any? { |item| parse_shot(item['name'], dims)[:key] == screen } }
      if group.nil?
        found_group = manifest['groups'].find { |g| has.call(g) }
        raise Error, "the gallery manifest has no screen #{screen}" unless found_group
      else
        found_group = manifest['groups'].find { |g| g['name'] == group }
        raise Error, "the gallery manifest has no group #{group}" unless found_group
        raise Error, "gallery group #{group} has no screen #{screen}" unless has.call(found_group)
      end
      one = { 'groups' => [{ 'name' => found_group['name'], 'title' => found_group['title'],
                             'items' => screen_items(found_group, screen, dims) }] }
      m = model(one, dimensions: dimensions, groups: groups)
      sc = m['groups'][0]['screens'][0]
      order = m['dimensions'].map { |d| d['key'] }
      # The values shown: each dimension's option, else the first value of the screen's first variant that has the
      # values chosen so far.
      asked = { 'theme' => theme, 'size' => size }
      choice = {}
      order.each do |k|
        if asked[k]
          choice[k] = asked[k]
          next
        end
        fits = sc['variants'].find { |v| choice.all? { |c, x| v['values'][c] == x } }
        choice[k] = (fits || sc['variants'][0])['values'][k]
      end
      find = ->(c) { sc['variants'].find { |v| order.all? { |k| v['values'][k] == c[k] } } }
      v = find.call(choice)
      unless v
        raise Error, "gallery screen #{screen} in group #{found_group['name']} has no " \
                     "#{order.map { |k| choice[k] }.join(' ')} screenshot"
      end
      # The dark shot, for readers whose setting is dark, when no theme was asked for; not when it's the same image.
      found = (find.call(order.to_h { |k| [k, k == 'theme' ? 'dark' : choice[k]] }) if theme.nil? && choice['theme'] != 'dark')
      dv = found if found && (found['url'] != v['url'] || found['url2x'] != v['url2x'])
      # The small copies only when every image shown has one, so light and dark readers see the same size.
      use_thumb = thumb == true && !v['thumb'].nil? && (dv.nil? || !dv['thumb'].nil?)
      text = (alt.nil? ? sc['title'] : alt).gsub(SPACES, ' ').delete_prefix(' ').delete_suffix(' ')
      { light: pick(v, use_thumb), dark: dv && pick(dv, use_thumb), href: v['url'], link: link == true, alt: text,
        loading: loading || 'lazy' }
    end

    def srcset(pick)
      pick[:src2x].nil? ? escape(pick[:src]) : "#{escape(pick[:src])}, #{escape(pick[:src2x])} 2x"
    end

    def picture_html(s)
      light = s[:light]
      img = "<img src=\"#{escape(light[:src])}\"#{" srcset=\"#{srcset(light)}\"" if light[:src2x]} " \
            "width=\"#{light[:width]}\" height=\"#{light[:height]}\" alt=\"#{escape(s[:alt])}\" " \
            "loading=\"#{s[:loading]}\" decoding=\"async\">"
      open = s[:link] ? "<a href=\"#{escape(s[:href])}\">" : ''
      close = s[:link] ? '</a>' : ''
      dark = s[:dark]
      return "#{open}#{img}#{close}\n" unless dark

      source = "<source media=\"(prefers-color-scheme: dark)\" srcset=\"#{srcset(dark)}\" " \
               "width=\"#{dark[:width]}\" height=\"#{dark[:height]}\">"
      "#{["#{open}<picture>", source, img, "</picture>#{close}"].join("\n")}\n"
    end
  end
end
