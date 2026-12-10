# frozen_string_literal: true

module VisualCI
  # The `dimensions` option (SPEC.md, "Validation" and "Dimensions"): its checks, and the dimensions it resolves to.
  module Gallery
    module_function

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

    private_class_method :dimension_entry, :dimensions?, :resolve_dimensions
  end
end
