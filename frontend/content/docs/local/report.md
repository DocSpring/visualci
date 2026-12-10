---
title: The report
description: A Local VisualCI run as one HTML file anyone can open from a CI artifact, read-only, with no server.
---

`visualci report` writes the results folder's run as a page: the same build and snapshot screens as [`visualci review`](/docs/local/review/), read-only, with every image inside one HTML file. Open it by double-clicking, from a downloaded CI artifact too.

```sh
visualci verify
visualci report
```

```console
$ visualci report
/home/me/my-app/.visualci/report.html
```

![visualci report's page for the same run, read-only: the changed, added and unchanged snapshots](/docs/local/report.png)

It prints the path it wrote: `report.html` in the results folder, or `--out <file>`. `--format zip` writes a zip holding the page and its images apart (`index.html` and `images/`), for a run with many large images: `report.zip` in the results folder, or `--out <file>`. It exits 0 when it wrote the report and 2 when it couldn't.

`visualci verify --report html` writes the report as part of the check. A report that can't be written is a warning there, and never changes verify's exit status.

The [GitHub Action in local mode](/docs/local/github-actions/) writes it into the `visualci-results-<name>` artifact, so anyone with access to the run can see every page without installing anything. After `visualci fetch`, `visualci report` shows the fetched run as `visualci review` compares it.

The report reads the results as verify wrote them, checked against visualci.yml's mappings, and never runs the comparison again.
