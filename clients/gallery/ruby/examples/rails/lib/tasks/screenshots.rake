# frozen_string_literal: true

namespace :screenshots do
  desc "Writes config/screenshots.json from VisualCI's gallery manifest, failing when it can't be read"
  task fetch: :environment do
    manifest = VisualCI::Gallery.fetch(Screenshots::URL) # raises VisualCI::Gallery::Error
    VisualCI::Gallery.render(manifest) # raises when it has nothing to show
    File.write(Screenshots::PATH, JSON.pretty_generate(manifest))
    puts "Wrote #{Screenshots::PATH}"
  end
end

# Every deploy that compiles assets fetches the screenshots first.
Rake::Task['assets:precompile'].enhance(['screenshots:fetch'])
