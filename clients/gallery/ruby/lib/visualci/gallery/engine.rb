# frozen_string_literal: true

module VisualCI
  module Gallery
    # In a view: `<%= visualci_gallery(manifest, title: nil, screens: SCREENS) %>`, or one screenshot with
    # `visualci_screenshot`.
    module Helper
      def visualci_gallery(manifest, **options)
        Gallery.render(manifest, **options).html_safe # rubocop:disable Rails/OutputSafety -- escaped by the renderer
      end

      # `<%= visualci_screenshot(manifest, screen: 'overview', link: true) %>`: one screenshot.
      def visualci_screenshot(manifest, **options)
        Gallery.screenshot(manifest, **options).html_safe # rubocop:disable Rails/OutputSafety -- escaped by the renderer
      end
    end

    # Adds the helper to every view and serves app/assets (visualci_gallery.js and visualci_gallery.css, the JS
    # library's ES5 build and stylesheet, copied in when the gem is built) to the asset pipeline.
    class Engine < ::Rails::Engine
      initializer 'visualci_gallery.helper' do
        ActiveSupport.on_load(:action_view) { include VisualCI::Gallery::Helper }
      end

      # Sprockets compiles only the files it's told to in production; Propshaft serves every asset path as it is, and
      # its config.assets has no precompile list (an OrderedOptions answers nil for it).
      initializer 'visualci_gallery.assets' do |app|
        assets = app.config.respond_to?(:assets) ? app.config.assets : nil
        assets.precompile += %w[visualci_gallery.js visualci_gallery.css] if assets && assets.precompile.is_a?(Array)
      end
    end
  end
end
