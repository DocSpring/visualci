# frozen_string_literal: true

module VisualCI
  # The `groups` and `group` options, and the manifest's versions (SPEC.md, "Validation" and "The model").
  module Gallery
    module_function

    # The group shown first, by name or by slug (a route's last segment), else the first.
    def shown_group(manifest, built, group)
      shown = built.find { |g| g['name'] == group } || built.find { |g| g['slug'] == group }
      if !group.nil? && shown.nil? && manifest['groups'].none? { |g| g['name'] == group }
        raise Error, 'gallery option group is invalid'
      end

      shown || built.first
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

    # groups: {name => {title, size, fit, pageTitle, description}}; size (one of `sizes`) and fit take their words as strings or symbols.
    def group_options(value, sizes)
      words = { 'size' => sizes, 'fit' => %w[cover contain] }
      opt(value, 'groups') do |v|
        v.is_a?(Hash) && v.values.all? do |entry|
          entry.is_a?(Hash) && entry.all? do |k, x|
            k = k.to_s
            (%w[title pageTitle description].include?(k) && (x.nil? || x.is_a?(String))) ||
              (words.key?(k) && (x.nil? || ((x.is_a?(String) || x.is_a?(Symbol)) && words[k].include?(x.to_s))))
          end
        end
      end.to_h { |k, entry| [k.to_s, entry.to_h { |ek, ev| [ek.to_s, ev.is_a?(Symbol) ? ev.to_s : ev] }] }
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

    private_class_method :shown_group, :group_options, :versions_model, :versions?
  end
end
