# frozen_string_literal: true

require_relative 'boot'

require 'rails'
require 'action_controller/railtie'
require 'action_view/railtie'

# The asset pipeline (Propshaft, or Sprockets with Gemfile.sprockets) and the gallery.
Bundler.require(*Rails.groups)

# A minimal Rails app with a screenshots page (/screenshots) and a homepage band of screenshots (/).
module Acme
  class Application < Rails::Application
    config.load_defaults 8.1
    config.eager_load = Rails.env.production?
    config.cache_store = :memory_store
    config.logger = Logger.new(nil) if Rails.env.test?
    config.secret_key_base = ENV.fetch('SECRET_KEY_BASE') { 'example-only' * 8 } unless Rails.env.production?
  end
end
