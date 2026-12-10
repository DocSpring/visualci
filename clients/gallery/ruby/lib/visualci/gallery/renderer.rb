# frozen_string_literal: true

module VisualCI
  module Gallery
    # The contract's markup from a model (SPEC.md, "The markup"): a port of the JS library's render.ts, line for line.
    class Renderer
      def initialize(model)
        @m = model
        @dims = model['dimensions']
        @id = Gallery.escape(model['id'])
        @below = model['title'].nil? ? 0 : 1
      end

      # The transition per device, as "mobile tablet desktop" lists, when it isn't the default.
      def transition_attrs
        kinds = @m['transition']
        ms = @m['transitionDuration']
        usual = Gallery::DEVICES.all? do |d|
          kinds[d] == Gallery::TRANSITION_DEFAULTS[d] && ms[d] == Gallery::TRANSITION_MS[kinds[d]]
        end
        return '' if usual

        %( data-vg-transition="#{Gallery::DEVICES.map { |d| kinds[d] }.join(' ')}") +
          %( data-vg-transition-ms="#{Gallery::DEVICES.map { |d| ms[d] }.join(' ')}")
      end

      def call
        out = []
        choice = start_choice
        dims = @dims.map { |d| "#{d['key']}:#{d['missing']}:#{d['values'].map { |v| v['key'] }.join(',')}" }.join(' ')
        portrait = size_dimension['values'].select { |v| v['shape'] == 'portrait' }.map { |v| v['key'] }.join(' ')
        out << %(<section class="vg" data-vg data-vg-layout="#{@m['layout']}" aria-label="#{esc(@m['label'])}" data-vg-dims="#{dims}") +
               (portrait.empty? ? '' : %( data-vg-portrait="#{portrait}")) +
               (@m['themeSwitch'] ? '' : ' data-vg-theme-source="page"') + preload_attr +
               (@m['deepLinks'] ? ' data-vg-links' : '') +
               (@m['zoom'] ? '' : ' data-vg-zoom="off"') +
               (@m['wrap'] ? '' : ' data-vg-wrap="off"') + transition_attrs +
               (@m['newBadges'].nil? ? '' : %( data-vg-new="#{@m['newBadges']}")) + '>'
        out << "<#{h(0)} class=\"vg-title\">#{esc(@m['title'])}</#{h(0)}>" unless @m['title'].nil?
        if (versions = @m['versions'])
          out << %(<div class="vg-versions" data-vg-options="#{esc(versions['options'])}">#{version_switch(versions)}</div>)
        end
        if @m['search']
          words = esc(text('search'))
          out << %(<div class="vg-search"><input type="search" class="vg-search-input" id="#{@id}-search" aria-label="#{words}" placeholder="#{words}" autocomplete="off"></div>)
        end
        @m['layout'] == 'strip' ? strip(choice, out) : grid(choice, out)
        if (see = @m['seeAll'])
          out << %(<p class="vg-see-all"><a href="#{esc(see['href'])}">#{esc(see['text'])}</a></p>)
        end
        if @m['credit']
          out << %(<p class="vg-credit">#{fill(text('credit'), '{link}', '<a href="https://visualci.com">VisualCI</a>')}</p>)
        end
        out << %(<dialog class="vg-box" aria-labelledby="#{@id}-box-title">)
        out << %(<div class="vg-box-bar"><#{h(@below)} class="vg-box-title" id="#{@id}-box-title"></#{h(@below)}>) +
               '<div class="vg-controls">' + box_switches +
               %(<button type="button" class="vg-icon" data-vg-step="-1" aria-label="#{esc(text('previous'))}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>) +
               %(<button type="button" class="vg-icon" data-vg-step="1" aria-label="#{esc(text('next'))}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M9 6l6 6-6 6"/></svg></button>) +
               '</div>' +
               %(<button type="button" class="vg-icon" data-vg-close aria-label="#{esc(text('close'))}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M6 6l12 12M18 6 6 18"/></svg></button>) +
               '</div>'
        out << '<div class="vg-box-view"></div>'
        out << '</dialog>'
        out << '</section>'
        "#{out.join("\n")}\n"
      end

      private

      def esc(text) = Gallery.escape(text)

      def text(key) = @m['text'][key]

      # One of the gallery's words (Text), escaped, with every `name` in it replaced by `html`.
      def fill(text, name, html) = esc(text).gsub(name) { html }

      def h(offset) = "h#{[@m['headingLevel'] + offset, 6].min}"

      def size_dimension = @dims.find { |d| d['key'] == 'size' }

      def shape_of(size) = size_dimension['values'].find { |v| v['key'] == size }['shape'] || 'landscape'

      # The size a narrow screen starts on: the last portrait size (sizes go from the widest down), if any.
      def narrow_size = size_dimension['values'].select { |v| v['shape'] == 'portrait' }.last&.dig('key')

      def combo_of(values) = @dims.map { |d| values[d['key']] }.join('.')

      # A dimension's switch: segmented buttons for two or three values, a select-only combobox for more.
      def dim_switch(d, keys, place, current)
        label = ->(k) { esc(d['values'].find { |v| v['key'] == k }['label']) }
        name = esc(d['label'])
        if keys.length <= 3
          return %(<div class="vg-seg" role="group" aria-label="#{name}" data-vg-dim="#{d['key']}">) +
                 keys.map { |k| %(<button type="button" data-vg-set="#{k}" aria-pressed="false">#{label.call(k)}</button>) }.join +
                 '</div>'
        end
        # "--" can't occur in a slug or a key, so these ids never meet another.
        list = "#{@id}-#{place}--#{d['key']}"
        %(<div class="vg-combo" data-vg-dim="#{d['key']}">) +
          %(<button type="button" class="vg-combo-button" role="combobox" aria-label="#{name}" aria-haspopup="listbox" aria-expanded="false" aria-controls="#{list}">#{label.call(current)}</button>) +
          %(<ul class="vg-combo-list" role="listbox" id="#{list}" aria-label="#{name}" hidden>) +
          keys.map { |k| %(<li role="option" id="#{list}--#{k}" data-vg-set="#{k}" aria-selected="false">#{label.call(k)}</li>) }.join +
          '</ul></div>'
      end

      # The Version switch: Latest, then each reported version, the one shown chosen in the markup.
      def version_switch(versions)
        all = [{ 'key' => 'latest', 'label' => text('latest'), 'manifest' => versions['latest'] }] + versions['list']
        name = esc(text('version'))
        attrs = ->(x) { %(data-vg-set="#{x['key']}" data-vg-manifest="#{esc(x['manifest'])}") }
        current = ->(x) { x['key'] == versions['current'] }
        if all.length <= 3
          return %(<div class="vg-seg" role="group" aria-label="#{name}" data-vg-dim="@version">) +
                 all.map { |x| %(<button type="button" #{attrs.call(x)} aria-pressed="#{current.call(x)}">#{esc(x['label'])}</button>) }.join +
                 '</div>'
        end
        list = "#{@id}-version"
        %(<div class="vg-combo" data-vg-dim="@version">) +
          %(<button type="button" class="vg-combo-button" role="combobox" aria-label="#{name}" aria-haspopup="listbox" aria-expanded="false" aria-controls="#{list}">#{esc(all.find(&current)['label'])}</button>) +
          %(<ul class="vg-combo-list" role="listbox" id="#{list}" aria-label="#{name}" hidden>) +
          all.map { |x| %(<li role="option" id="#{list}--#{x['key']}" #{attrs.call(x)} aria-selected="#{current.call(x)}">#{esc(x['label'])}</li>) }.join +
          '</ul></div>'
      end

      # A switch for each dimension with two or more of `values` (not the theme's without its switch).
      def switches(values, place, current)
        @dims.select { |d| values[d['key']].length > 1 && (d['key'] != 'theme' || @m['themeSwitch']) }
             .map { |d| dim_switch(d, values[d['key']], place, current[d['key']]) }.join
      end

      # The full-size view's switches (the grid's): every value any group has.
      def box_switches
        return '' unless @m['layout'] == 'grid'

        all = @dims.to_h do |d|
          [d['key'], d['values'].map { |v| v['key'] }.select { |k| @m['groups'].any? { |g| g['values'][d['key']].include?(k) } }]
        end
        switches(all, 'box', all.transform_values(&:first))
      end

      # Preloading with the defaults needs no attribute; off, or with caps of the site's own, says so.
      def preload_attr
        p = @m['preload']
        return '' if p.nil?
        return ' data-vg-preload="off"' if p == 'off'

        %( data-vg-preload="fold=#{p['fold']} count=#{p['count']} bytes=#{p['bytes']} parallel=#{p['parallel']}")
      end

      # The sizes the preloader caps by, where the manifest gives them: of the card's image (src), of the full-size
      # one when the card shows a thumbnail, and of the 2x copy.
      def bytes_attrs(v)
        thumb = v['thumb']
        shown = thumb ? thumb['bytes'] : v['bytes']
        (shown.nil? ? '' : %( data-vg-bytes="#{shown}")) +
          (thumb && !v['bytes'].nil? ? %( data-vg-full-bytes="#{v['bytes']}") : '') +
          (v['url2x'] && !v['bytes2x'].nil? ? %( data-vg-2x-bytes="#{v['bytes2x']}") : '')
      end

      # The starting choice: the first group's first value of each dimension (the grid), or the first value any group
      # has (the strip).
      def start_choice
        @dims.to_h do |d|
          [d['key'],
           if @m['layout'] == 'strip'
             d['values'].find { |v| @m['groups'].any? { |g| g['values'][d['key']].include?(v['key']) } }['key']
           else
             @m['groups'][0]['values'][d['key']][0]
           end]
        end
      end

      # A group's start: the choice's value of each dimension when the group has it, else the group's first.
      def group_choice(g, choice)
        @dims.to_h do |d|
          have = g['values'][d['key']]
          [d['key'], have.include?(choice[d['key']]) ? choice[d['key']] : have[0]]
        end
      end

      # A card's combination for a choice: its own first value of each dimension (but a "hide" one, where the card is
      # off) it lacks the chosen one of. A strip's card can lack an "error" dimension's value its group doesn't have.
      def card_combo(sc, choice)
        lacks = ->(d) { d['missing'] != 'hide' && sc['variants'].none? { |v| v['values'][d['key']] == choice[d['key']] } }
        out = @dims.to_h { |d| [d['key'], lacks.call(d) ? sc['variants'][0]['values'][d['key']] : choice[d['key']]] }
        # The card's first value must also go with the rest of the combination: take it from a variant that has the
        # rest.
        @dims.each do |d|
          next unless lacks.call(d)

          match = sc['variants'].find { |v| @dims.all? { |e| e['key'] == d['key'] || v['values'][e['key']] == out[e['key']] } }
          out[d['key']] = match['values'][d['key']] if match
        end
        out
      end

      # Off for a choice: some "hide" dimension's chosen value isn't among the card's.
      def card_off?(sc, choice)
        @dims.any? { |d| d['missing'] == 'hide' && sc['variants'].none? { |v| v['values'][d['key']] == choice[d['key']] } }
      end

      # One card: a link to its image for the choice (which hydrate() turns into the full-size view), the images, its
      # title and caption.
      def card(g, sc, choice, variants, heading, caption, narrow = nil)
        imgs = []
        variants.each do |v|
          same = imgs.find do |i|
            f = i[0]
            f['url'] == v['url'] && f['url2x'] == v['url2x'] && f['thumb']&.dig('url') == v['thumb']&.dig('url')
          end
          same ? same << v : imgs << [v]
        end
        combo = card_combo(sc, choice)
        holds = ->(i, c) { i.any? { |v| combo_of(v['values']) == combo_of(c) } }
        first = imgs.find { |i| holds.call(i, combo) } || imgs[0]
        themes = g['values']['theme']
        follows = themes.include?('light') && themes.include?('dark')
        marks_for = lambda do |c|
          at = card_combo(sc, c)
          lambda do |i|
            next(holds.call(i, at) ? '' : nil) unless follows

            marks = %w[light dark].select { |t| holds.call(i, card_combo(sc, c.merge('theme' => t))) }
            marks.empty? ? nil : marks.join(' ')
          end
        end
        shown = marks_for.call(choice)
        narrow_shown = narrow ? marks_for.call(narrow) : ->(_) {}
        badge = !@m['newBadges'].nil? && !sc['since'].nil?
        %(<li class="vg-card" data-vg-screen="#{esc(sc['key'])}") +
          (card_off?(sc, choice) ? ' data-vg-off' : '') +
          (narrow && card_off?(sc, narrow) ? ' data-vg-narrow-off' : '') +
          (g['fit'] == 'contain' ? ' data-vg-fit="contain"' : '') +
          (badge ? %( data-vg-since="#{esc(sc['since'])}") : '') + '>' +
          %(<a class="vg-thumb" href="#{esc(first[0]['url'])}" data-vg-open aria-label="#{fill(text('open'), '{title}', esc(sc['title']))}">) +
          imgs.map { |i| image(g, sc['title'], i, shown.call(i), narrow_shown.call(i)) }.join + '</a>' +
          badge_html(badge, sc) +
          %(<#{heading} class="vg-card-title">#{esc(sc['title'])}</#{heading}>) +
          (caption && !sc['caption'].nil? ? %(<p class="vg-caption">#{esc(sc['caption'])}</p>) : '') +
          '</li>'
      end

      # The New badge (when it shows): a link to the change in VisualCI when the screen has one, else a label.
      def badge_html(badge, sc)
        return '' unless badge
        return %(<span class="vg-new" hidden>#{esc(text('new'))}</span>) if sc['change'].nil?

        label = fill(text('change'), '{title}', esc(sc['title']))
        %(<a class="vg-new" href="#{esc(sc['change'])}" aria-label="#{label}" hidden>#{esc(text('new'))}</a>)
      end

      # An image, for the combinations its variants are; its alt text names the values that differ within the group.
      def image(g, title, variants, shown, narrow)
        v = variants[0]
        parts = [title]
        @dims.each do |d|
          next if g['values'][d['key']].length < 2

          parts << d['values'].select { |x| variants.any? { |w| w['values'][d['key']] == x['key'] } }
                              .map { |x| x['label'] }.join(text('and'))
        end
        thumb = v['thumb']
        %(<img class="vg-img" data-vg-for="#{variants.map { |w| combo_of(w['values']) }.join(' ')}") +
          (shown.nil? ? '' : %( data-vg-shown="#{shown}")) +
          (narrow.nil? ? '' : %( data-vg-narrow="#{narrow}")) +
          %( src="#{esc(thumb ? thumb['url'] : v['url'])}") +
          (thumb ? %( data-src-full="#{esc(v['url'])}") : '') +
          (v['url2x'] ? %( data-src-2x="#{esc(v['url2x'])}") : '') +
          bytes_attrs(v) +
          (v['color'] ? %( data-vg-color="#{v['color']}") : '') +
          (v['thumbhash'] ? %( data-vg-thumbhash="#{v['thumbhash']}") : '') +
          %( width="#{v['width']}" height="#{v['height']}" alt="#{esc(parts.join(', '))}" loading="lazy" decoding="async">)
      end

      def grid(choice, out)
        groups = @m['groups']
        tabs = groups.length > 1
        if tabs
          out << %(<div class="vg-tabs" role="tablist" aria-label="#{esc(@m['label'])}">)
          groups.each { |g| out << tab(g) }
          out << '</div>'
        end
        small = narrow_size
        groups.each do |g|
          start = group_choice(g, choice)
          narrow = small && g['values']['size'].include?(small) && start['size'] != small ? start.merge('size' => small) : nil
          out << %(<div class="vg-panel" id="#{@id}-panel-#{g['slug']}" data-vg-shape="#{shape_of(start['size'])}") +
                 (narrow ? ' data-vg-narrow' : '') +
                 (tabs ? %( role="tabpanel" aria-labelledby="#{@id}-tab-#{g['slug']}") : '') +
                 (g['slug'] == @m['group'] ? '' : ' hidden') + '>'
          controls = switches(g['values'], "panel-#{g['slug']}", start)
          out << %(<div class="vg-bar"><#{h(@below)} class="vg-group-title">#{esc(g['title'])}</#{h(@below)}>) +
                 (controls.empty? ? '' : %(<div class="vg-controls">#{controls}</div>)) + '</div>'
          out << '<ul class="vg-grid">'
          g['screens'].each { |sc| out << card(g, sc, start, sc['variants'], h(@below + 1), true, narrow) }
          out << '</ul>'
          out << '</div>'
        end
        out << %(<p class="vg-empty" role="status" hidden>#{esc(text('empty'))}</p>) if @m['search']
      end

      # A group's tab: a button, or with tabPaths a link to its page (SPEC.md, "Tab URLs").
      def tab(group)
        on = group['slug'] == @m['group']
        ids = %( id="#{@id}-tab-#{group['slug']}" aria-controls="#{@id}-panel-#{group['slug']}") +
              %( aria-selected="#{on}" tabindex="#{on ? 0 : -1}")
        name = esc(group['name'])
        return %(<button type="button" role="tab"#{ids}>#{name}</button>) if @m['tabPaths'].nil?

        %(<a role="tab" href="#{esc(@m['tabPaths'])}/#{group['slug']}"#{ids}) +
          (group['pageTitle'].nil? ? '' : %( data-vg-page-title="#{esc(group['pageTitle'])}")) +
          (group['description'].nil? ? '' : %( data-vg-page-description="#{esc(group['description'])}")) +
          ">#{name}</a>"
      end

      def strip(choice, out)
        out << %(<div class="vg-panel" id="#{@id}-strip" data-vg-shape="#{shape_of(choice['size'])}">)
        out << %(<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1" aria-label="#{esc(text('back'))}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>)
        out << '<ul class="vg-grid vg-track">'
        @m['groups'].each do |g|
          g['screens'].each do |sc|
            next if card_off?(sc, choice)

            combo = card_combo(sc, choice)
            variants = sc['variants'].select { |v| @dims.all? { |d| d['key'] == 'theme' || v['values'][d['key']] == combo[d['key']] } }
            out << card(g, sc, choice, variants, h(@below), false)
          end
        end
        out << '</ul>'
        out << %(<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1" aria-label="#{esc(text('forward'))}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M9 6l6 6-6 6"/></svg></button></div>)
        out << '</div>'
      end
    end
  end
end
