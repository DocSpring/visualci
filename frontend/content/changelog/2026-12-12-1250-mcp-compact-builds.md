MCP's `get_build` answers are shorter. Each listed snapshot leaves out fields that are null, false, 0 or empty, and the answer's `legend` says so: a snapshot with no `review` hasn't been reviewed. A client that expects a field should treat a missing one as empty.

Two new options list one part of a big build: `states` (`"removed"`) and `fields` (`"name,state,change,url"`). The legend now explains flags like `flaky` whenever a listed snapshot has them. `contact_sheet` takes `images: "links"`, which sends links to each snapshot's images in place of the picture.
