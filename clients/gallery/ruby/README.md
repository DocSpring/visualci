# visualci-gallery (Ruby)

A screenshots page from a VisualCI [public gallery](https://visualci.com/docs/gallery/) manifest, rendered in Ruby as
the [gallery contract](../contract/SPEC.md)'s markup: byte for byte what the `visualci-gallery` JS library renders, so
the library's script hydrates it (tabs, light and dark, desktop and phone, the full-size view).

[The guide](https://visualci.com/docs/gallery/ruby/) covers Rails, Rack, theming and deploys. Its examples are apps in
[examples/](examples/), and their tests boot them.

```ruby
require 'visualci/gallery'

manifest = VisualCI::Gallery.fetch('https://app.visualci.com/g/acme/web/gallery.json') # raises VisualCI::Gallery::Error
html = VisualCI::Gallery.render(manifest, title: nil, layout: 'strip', theme_switch: false,
                                          screens: { 'screenshots/templates' => { title: 'Templates' } },
                                          see_all: { href: '/screenshots' })
```

`fetch(url, ref: 'v2.0.0')` reads that version's manifest in place of the main one, for a page that always shows
that release (versioned docs): `ref` is a version's label or key, and `VisualCI::Gallery.manifest_url(url, ref)` gives
the URL it reads (raising `VisualCI::Gallery::Error` for a ref it can't be).

`fetch` raises when the manifest can't be read, and `render` raises when it has nothing to show or the options are
invalid. A site that mustn't fail at request time fetches the manifest when it builds (a Docker build step that
writes it to a file, failing the build if it can't) and renders from that file.

## Rails

The gem's engine adds a view helper and serves the library's files to the asset pipeline:

```erb
<%= stylesheet_link_tag 'visualci_gallery' %>
<%= visualci_gallery(JSON.parse(File.read(Rails.root.join('config/screenshots.json'))), title: nil) %>
<%= javascript_include_tag 'visualci_gallery' %>
<script nonce="<%= content_security_policy_nonce %>">
  document.querySelectorAll('[data-vg]').forEach(function (el) { VisualCIGallery.hydrate(el); });
</script>
```

Without Rails, serve the two files from `VisualCI::Gallery::ASSETS` (`javascripts/visualci_gallery.js` and
`stylesheets/visualci_gallery.css` under it).

`visualci_gallery.js` is the library's ES5 build (it sets `window.VisualCIGallery`); `visualci_gallery.css` is its
stylesheet, styled through the `--vg-*` CSS variables.

## Options

Keyword arguments, the contract's options in Ruby spelling: `title` (default `text`'s `label`, "Screenshots"; `nil` for no heading),
`heading_level`, `id`, `dimensions` (the ways a screen's shots differ, over the built-in `theme` and `size`: `[{ key: 'lang', label: 'Language', values: [{ key: 'en', label: 'English' }, { key: 'fr', label: 'Français' }] }]`), `screens`, `order`, `groups` (`{ 'Mac approver' => { size: 'desktop', fit: 'contain' } }` for an app's windows), `group_order`, `credit`, `layout` (`'grid'` or `'strip'`),
`theme_switch`, `see_all`, `preload` (`false` turns predictive preloading off; `{ count: 100, bytes: 20_000_000 }`
sets its caps, any of `fold`, `count`, `bytes` and `parallel`, the rest keeping their defaults), `deep_links` (`true`
puts the shown tab, open screen and chosen values in the URL's hash), `text` (the gallery's own words, any of `label`,
`open`, `previous`, `next`, `close`, `back`, `forward`, `credit`, `and`, `search`, `empty`, `new`, `change`, `version`
and `latest`:
`{ label: 'Captures', close: 'Fermer' }`), `search` (the grid's search box, filtering cards by title and caption: a
number, default `40`, shows it once the gallery has that many screens; `true` always, `false` never), `zoom` (`false`
turns off zooming in the full-size view), `wrap` (`false` stops previous and next in the full-size view at the first and
last screens, instead of going round), `transition` (`'none'`, `'slide'` or `'crossfade'`, or a Hash of any of
`mobile`, `tablet` and `desktop`: how the full-size view goes to the next picture; default slide on phones and tablets,
none on desktop), `transition_duration` (milliseconds from 0 to 5000, or a Hash by device; default 250 for slide, 150 for
crossfade), `new_badges` (`true` marks screens whose picture changed in the last 30
days New, or a number of days from 1 to 3650; default off) and `versions` (`true` shows a Version switch, Latest and
each release the manifest lists, when it lists any; the grid only, default off).
Hash keys may be strings or symbols.

## One screenshot

`VisualCI::Gallery.screenshot(manifest, screen: 'overview')` returns one screenshot as HTML, an `<img>` or a `<picture>` with the dark shot, and the
Markdown function a README's form ([One screenshot](https://visualci.com/docs/gallery/screenshot/)).

## Development

`ruby -Ilib test/gallery_test.rb` checks the contract's golden fixtures. The example apps have their own Gemfiles:
`bundle install && bundle exec ruby test/app_test.rb` in `examples/rails` (and with `BUNDLE_GEMFILE=Gemfile.sprockets`)
and in `examples/rack`, after `bin/assets`. `bin/assets` copies the JS library's build
into `app/assets` before `gem build`.
