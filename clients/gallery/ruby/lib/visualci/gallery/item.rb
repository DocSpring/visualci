# frozen_string_literal: true

module VisualCI
  # What a manifest item gives the variant it sets (SPEC.md, "Pairing"): its size, its thumbnail, and the placeholders
  # shown until it loads.
  module Gallery
    COLOR = /\A#[0-9A-Fa-f]{6}\z/
    THUMBHASH = %r{\A(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?\z}

    module_function

    # `bytes`, `thumb`, `color` and `thumbhash`. A color that isn't #rrggbb (either case; lower-cased here) or a
    # thumbhash that isn't 8 to 100 characters of standard padded base64 is ignored, never an error.
    def item_fields(item)
      t = item['thumb']
      color = item['color']
      hash = item['thumbhash']
      {
        'bytes' => item['bytes']&.to_i,
        'thumb' => t && { 'url' => t['url'], 'width' => t['width'].to_i, 'height' => t['height'].to_i,
                          'bytes' => t['bytes']&.to_i },
        'color' => color.is_a?(String) && COLOR.match?(color) ? color.downcase : nil,
        'thumbhash' => hash.is_a?(String) && hash.length.between?(8, 100) && THUMBHASH.match?(hash) ? hash : nil
      }
    end
  end
end
