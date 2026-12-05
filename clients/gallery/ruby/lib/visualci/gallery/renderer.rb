# frozen_string_literal: true

module VisualCI
  module Gallery
    # The contract's markup from a model (SPEC.md, "The markup"): a port of the JS library's render.ts, line for line.
    class Renderer
      def initialize(model)
        @m = model
        @id = Gallery.escape(model['id'])
        @below = model['title'].nil? ? 0 : 1
      end

      def call
        out = []
        size = @m['layout'] == 'strip' ? strip_size : @m['groups'][0]['sizes'][0]
        out << %(<section class="vg" data-vg data-vg-layout="#{@m['layout']}" aria-label="#{esc(@m['label'])}" ) +
               %(data-vg-size="#{size}"#{@m['themeSwitch'] ? '' : ' data-vg-theme-source="page"'}#{preload_attr}>)
        out << "<#{h(0)} class=\"vg-title\">#{esc(@m['title'])}</#{h(0)}>" unless @m['title'].nil?
        @m['layout'] == 'strip' ? strip(out) : grid(out)
        if (see = @m['seeAll'])
          out << %(<p class="vg-see-all"><a href="#{esc(see['href'])}">#{esc(see['text'])}</a></p>)
        end
        if @m['credit']
          out << '<p class="vg-credit">Screenshots by <a href="https://visualci.com">VisualCI</a></p>'
        end
        out << %(<dialog class="vg-box" aria-labelledby="#{@id}-box-title">)
        out << %(<div class="vg-box-bar"><#{h(@below)} class="vg-box-title" id="#{@id}-box-title"></#{h(@below)}>) +
               '<div class="vg-controls">' +
               (@m['themeSwitch'] ? themes : '') +
               (@m['layout'] == 'grid' ? sizes(%w[desktop phone], ' vg-box-sizes') : '') +
               '<button type="button" class="vg-icon" data-vg-step="-1" aria-label="Previous screen">‹</button>' \
               '<button type="button" class="vg-icon" data-vg-step="1" aria-label="Next screen">›</button>' \
               '</div>' \
               '<button type="button" class="vg-icon" data-vg-close aria-label="Close">×</button>' \
               '</div>'
        out << '<div class="vg-box-view"></div>'
        out << '</dialog>'
        out << '</section>'
        "#{out.join("\n")}\n"
      end

      private

      def esc(text) = Gallery.escape(text)

      def h(offset) = "h#{[@m['headingLevel'] + offset, 6].min}"

      def themes
        '<div class="vg-seg" role="group" aria-label="Theme">' \
          '<button type="button" data-vg-set-theme="light" aria-pressed="false">Light</button>' \
          '<button type="button" data-vg-set-theme="dark" aria-pressed="false">Dark</button>' \
          '</div>'
      end

      def sizes(list, extra = '')
        %(<div class="vg-seg#{extra}" role="group" aria-label="Screen size">) +
          list.map { |s| %(<button type="button" data-vg-set-size="#{s}" aria-pressed="false">#{SIZE_LABEL[s]}</button>) }.join +
          '</div>'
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

      def image(title, v, themes)
        alt = "#{title}, #{SIZE_LABEL[v['size']].downcase}, #{themes.join(' and ')}"
        thumb = v['thumb']
        %(<img class="vg-img" data-vg-size="#{v['size']}" data-vg-theme="#{themes.join(' ')}" src="#{esc(thumb ? thumb['url'] : v['url'])}") +
          (thumb ? %( data-src-full="#{esc(v['url'])}") : '') +
          (v['url2x'] ? %( data-src-2x="#{esc(v['url2x'])}") : '') +
          bytes_attrs(v) +
          %( width="#{v['width']}" height="#{v['height']}" alt="#{esc(alt)}" loading="lazy" decoding="async">)
      end

      def card(sc, sizes, heading, caption, fit)
        imgs = []
        shown = []
        first = nil
        sizes.each do |size|
          at = sc['variants'].select { |v| v['size'] == size }
          next if at.empty?

          shown << size
          first ||= at[0]
          # Every size has both themes (the model refuses a screen without); the same image for both is shown once.
          if at[0]['url'] == at[1]['url'] && at[0]['url2x'] == at[1]['url2x'] &&
             at[0]['thumb']&.dig('url') == at[1]['thumb']&.dig('url')
            imgs << image(sc['title'], at[0], %w[light dark])
          else
            at.each { |v| imgs << image(sc['title'], v, [v['theme']]) }
          end
        end
        %(<li class="vg-card" data-vg-screen="#{esc(sc['key'])}" data-vg-sizes="#{shown.join(' ')}") +
          (fit == 'contain' ? ' data-vg-fit="contain"' : '') + '>' +
          %(<a class="vg-thumb" href="#{esc(first['url'])}" data-vg-open aria-label="#{esc(sc['title'])}: view full size">) +
          imgs.join + '</a>' +
          %(<#{heading} class="vg-card-title">#{esc(sc['title'])}</#{heading}>) +
          (caption && !sc['caption'].nil? ? %(<p class="vg-caption">#{esc(sc['caption'])}</p>) : '') +
          '</li>'
      end

      def grid(out)
        groups = @m['groups']
        tabs = groups.length > 1
        if tabs
          out << %(<div class="vg-tabs" role="tablist" aria-label="#{esc(@m['label'])}">)
          groups.each_with_index do |g, i|
            out << %(<button type="button" role="tab" id="#{@id}-tab-#{g['slug']}" aria-controls="#{@id}-panel-#{g['slug']}") +
                   %( aria-selected="#{i.zero?}" tabindex="#{i.zero? ? 0 : -1}">#{esc(g['name'])}</button>)
          end
          out << '</div>'
        end
        groups.each_with_index do |g, i|
          out << %(<div class="vg-panel" id="#{@id}-panel-#{g['slug']}" data-vg-sizes="#{g['sizes'].join(' ')}") +
                 (tabs ? %( role="tabpanel" aria-labelledby="#{@id}-tab-#{g['slug']}") : '') +
                 (i.positive? ? ' hidden' : '') + '>'
          controls = (@m['themeSwitch'] ? themes : '') + (g['sizes'].length > 1 ? sizes(g['sizes']) : '')
          out << %(<div class="vg-bar"><#{h(@below)} class="vg-group-title">#{esc(g['title'])}</#{h(@below)}>) +
                 (controls.empty? ? '' : %(<div class="vg-controls">#{controls}</div>)) + '</div>'
          out << '<ul class="vg-grid">'
          g['screens'].each { |sc| out << card(sc, g['sizes'], h(@below + 1), true, g['fit']) }
          out << '</ul>'
          out << '</div>'
        end
      end

      def strip_size
        @m['groups'].any? { |g| g['sizes'].include?('desktop') } ? 'desktop' : 'phone'
      end

      def strip(out)
        size = strip_size
        out << %(<div class="vg-panel" id="#{@id}-strip" data-vg-sizes="#{size}">)
        out << '<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1" aria-label="Scroll back">‹</button>'
        out << '<ul class="vg-grid vg-track">'
        @m['groups'].each do |g|
          g['screens'].each do |sc|
            out << card(sc, [size], h(@below), false, g['fit']) if sc['variants'].any? { |v| v['size'] == size }
          end
        end
        out << '</ul>'
        out << '<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1" aria-label="Scroll forward">›</button></div>'
        out << '</div>'
      end
    end
  end
end
