# frozen_string_literal: true

# region: csp
Rails.application.configure do
  config.content_security_policy do |policy|
    policy.default_src :self
    policy.img_src :self, 'https://app.visualci.com' # the screenshots
    policy.script_src :self
    policy.style_src :self
  end
  config.content_security_policy_nonce_generator = ->(_request) { SecureRandom.base64(16) }
  config.content_security_policy_nonce_directives = %w[script-src]
end
# endregion: csp
