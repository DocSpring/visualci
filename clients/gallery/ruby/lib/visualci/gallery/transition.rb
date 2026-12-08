# frozen_string_literal: true

module VisualCI
  # The full-size view's transition between pictures, per device (SPEC.md, "Options"): the options `transition` and
  # `transitionDuration`, checked and resolved for the model.
  module Gallery
    # The transition's length when the options set none, per kind; the devices it can differ on (a touch screen under
    # 768 px wide is mobile, a wider one tablet, anything with a fine pointer or hover desktop), and its kind on each
    # when the options set none.
    TRANSITION_MS = { 'none' => 0, 'slide' => 250, 'crossfade' => 150 }.freeze
    DEVICES = %w[mobile tablet desktop].freeze
    TRANSITION_DEFAULTS = { 'mobile' => 'slide', 'tablet' => 'slide', 'desktop' => 'none' }.freeze

    module_function

    # The kinds and lengths per device, in the contract's order of checks: transition, then transitionDuration.
    def transition_model(transition, duration)
      transition = opt(transition, 'transition') { |v| per_device?(v) { |x| TRANSITION_MS.key?(x.to_s) } }
      duration = opt(duration, 'transitionDuration') { |v| per_device?(v) { |x| integral?(x) && x >= 0 && x <= 5000 } }
      kinds = DEVICES.to_h { |d| [d, for_device(transition, d)&.to_s || TRANSITION_DEFAULTS[d]] }
      [kinds, DEVICES.to_h { |d| [d, for_device(duration, d)&.to_i || TRANSITION_MS[kinds[d]]] }]
    end

    # One value for every device, or a Hash of any of DEVICES (string or symbol keys), each nil or a value.
    def per_device?(value, &check)
      return check.call(value) unless value.is_a?(Hash)

      value.all? { |k, x| DEVICES.include?(k.to_s) && (x.nil? || check.call(x)) }
    end

    def for_device(value, device)
      return value unless value.is_a?(Hash)

      value.fetch(device) { value[device.to_sym] }
    end
  end
end
