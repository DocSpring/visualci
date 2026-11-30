# visualci (Ruby)

RSpec helpers for [VisualCI](https://visualci.com): queue PDFs, images, JSON, HTML and text as snapshots during a run; they're uploaded
with the `visualci` CLI when the run ends. Rendering, diffing and review happen on the server.

```ruby
# spec_helper.rb
require 'visualci/rspec'
RSpec.configure { |c| c.include VisualCI::RSpec }

# in a spec
expect_pdf_to_match_visual('invoice_typical', pdf_path)               # the project's renderer
expect_pdf_to_match_visual('editable_form', pdf_path, engine: :mutool)
expect_image_to_match_visual('signup_form/dark/1280', screenshot_path, threshold: 0.1)

# snapshot tests, reviewed on VisualCI instead of failing the example
expect_json_to_match_snapshot('api/users/show', JSON.parse(response.body))   # key order doesn't matter
expect_html_to_match_snapshot('emails/welcome', mail.html_part.body.to_s)    # nor attribute order or whitespace
expect_text_to_match_snapshot('reports/monthly', report.to_s)
```

Projects that already use rspec-snapshot can send their existing files with the CLI instead:
`visualci upload --from rspec spec`.

In CI, create the build once before the shards run and export its id:

```sh
export VISUALCI_BUILD_ID=$(visualci build create --shards $CIRCLE_NODE_TOTAL)
bin/rspec            # each shard uploads and finalizes its own snapshots at exit
visualci build finalize --wait   # optional: wait for the result (strict and wait modes)
```

Set `VISUALCI_TOKEN` (a project token) to enable it. Without `VISUALCI_BUILD_ID`, a local build is created, so a
laptop's run is compared with the baseline using the server's renderer.
