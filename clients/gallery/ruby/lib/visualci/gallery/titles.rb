# frozen_string_literal: true

module VisualCI
  # A screen's title and caption (SPEC.md, "Screens"): the screens option's, else its manifest items' (visualci.yml's
  # gallery.entries), else a title made from its key.
  module Gallery
    module_function

    # `["billing", "free"]` → "Billing, free"; `["newSession"]` → "New session"; `["iOSSettings"]` → "iOS settings".
    def humanize(segments)
      lead = true
      text = segments.map do |segment|
        title_words(segment).split(' ', -1).map do |word|
          keep = lead || !/\A[A-Z][a-z0-9]+\z/.match?(word)
          lead = false unless word.empty?
          keep ? word : word.downcase
        end.join(' ')
      end.join(', ')
      # A first word with a capital after its first letter (iOS, iPhone, eBay) keeps its case.
      return text if text.empty? || /\A[^ ,]+?[A-Z]/.match?(text)

      text[0].upcase + text[1..]
    end

    # camelCase and acronyms into words (newSession, APIKeys), keeping iOS and iPhone whole.
    def title_words(part)
      part.gsub(/(^|[^A-Za-z0-9])([a-z])([A-Z])/, "\\1\\2\u001f\\3")
          .gsub(/([a-z0-9])([A-Z])/, '\1 \2')
          .gsub(/([A-Z])([A-Z][a-z])/, '\1 \2')
          .delete("\u001f")
          .gsub(/[-_ ]+/, ' ')
          .gsub(/\A +| +\z/, '')
    end

    # Each screen key's title and caption from its items: the first non-empty string `title` and `description`.
    def screen_words(shots)
      out = Hash.new { |h, k| h[k] = {} }
      shots.each do |item, shot|
        words = out[shot[:key]]
        words['title'] ||= item['title'] if item['title'].is_a?(String) && item['title'] != ''
        words['caption'] ||= item['description'] if item['description'].is_a?(String) && item['description'] != ''
      end
      out
    end

    private_class_method :title_words, :screen_words
  end
end
