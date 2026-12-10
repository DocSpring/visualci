# `visualci init` fixtures

One repository layout per file, from the real tool's defaults, for `tests/init.rs`. Each file is:

- a first line `# <what it is>`;
- `--- <path>` lines, each starting a file. A `.png`, `.jpg` or `.pdf` gets a small generated image or PDF; any other
  file gets the lines below it, up to the next `---`. Everything git doesn't ignore (by the layout's own
  `.gitignore`) is committed: committed images are references, ignored or untracked ones are what a test run wrote;
- `=== visualci.yml`, then the file `visualci init` should write.

A `+++ <path>` line is a file a test run wrote that the layout's `.gitignore` doesn't cover: it's left uncommitted.
