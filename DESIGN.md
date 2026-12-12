# Design

How VisualCI looks, reads and behaves: the review app (app.visualci.com), the landing page and docs, the emails, the
PR comments and checks, the CLI and the MCP server's words. Agents read this before they design or change anything a
person sees, and run its checklist before they call it done. Design skills that look for a `DESIGN.md` (Hallmark's
pre-flight, for one) treat it as the locked system: screens share it rather than differ from each other.
`docs/design.md` is the architecture; this file is the look and the words.

It describes what's on main. Lines marked **(in review)** describe a pull request that hasn't merged yet; lines
marked **(goal)** describe where a screen should go and isn't yet.

## The rules in one screen

1. **One idea per screen.** Say what the screen is for in one sentence. That sentence is its headline, and nothing on
   it argues with it.
2. **One primary action per screen.** On a snapshot that's Approve; on an empty project, the command that sends its
   first build. Everything else is a secondary button or a text link.
3. **The real product is the picture.** Real snapshots, diffs and builds from the seeded demo, never drawings of them.
4. **Subtract first.** A change that only adds needs a reason. Write down what it removed.
5. **Count it.** A change to a flow gives its steps, fields, waits and new words in the PR. They mustn't grow.
6. **The first run and the empty states are designed**, not left to fall out of the full demo.
7. **The reader's words.** The vocabulary below, on every screen a newcomer sees.
8. **One string, every surface.** The same thing reads the same in the app, the PR comment, the email, the CLI and the
   MCP server's answers.

## Words

A newcomer meets these words and no others on the landing page, the setup checklist, the empty states and a build's
first screens:

| Say | Not (until the person goes looking for it) |
|---|---|
| build | run, job, batch |
| snapshot (a PDF, screenshot or text file the tests produce) | item, artifact, source |
| page (of a PDF) | render, page image |
| baseline (what's approved), base build | lineage, ancestor |
| changed, added, removed, unchanged | diff state, score |
| approve, reject | accept, promote, move the baseline |
| waiting for review | pending, needs action |
| masked areas, threshold | ignore rule, diff settings, fingerprint |
| organization, project, member, admin, read | tenant, namespace, ACL |
| token | key, secret, credential |
| PDF renderer (PDFBox, mutool) | engine, render environment, renderer id |

Deeper pages (the docs' reference section, project Settings, staff screens, `visualci --help`'s advanced commands)
use the precise terms from `docs/design.md`.

- Labels in the UI, sentences in the docs. A label is a noun or a verb with its object ("Approve all", "Add a GitHub
  organization").
- Roles read Admin, Member and Read wherever they're shown, as one list. **(in review: #476, `components/roles.ts`)**
- No marketing adjectives on product screens. The landing page's claims are real numbers or none.
- A message says what happened and the one thing to do next. A help text says what a setting does, not what it's
  called again.
- Don't write "kept" for something a review leaves alone: say what happens ("stays the baseline").

## The system

The tokens live in code, in the `:root` blocks of `frontend/src/styles/tokens.css`, light first and dark after.
Use a token by name (`var(--color-accent)`). A value that doesn't exist yet goes into the token block first, under a
name. The palette is cool paper, charcoal ink and one cobalt accent.

**Colour.**
- **The accent is one signal:** links, the selected tab or segment, focus and the chosen option. Buttons use
  `--color-button`, a blue dark enough for white text in both themes.
- **The state colours mean a snapshot's state, never decoration:** changed (amber), added (green), removed (red), each
  with a `-soft` fill and a `-line` border. Approve is green because approving is what makes a change the baseline.
- **Red is for failures and destructive actions**, with one exception: removed is a snapshot's state, shown in the
  same red as the other state colours are shown (a pill, a line), never as an alarm.
- **Regions are magenta** (`--color-region`), a colour no screenshot is likely to use, so a changed region always
  stands out from the page under it.
- **Dark mode is designed, not inverted.** Every screen is checked in both, and follows the system unless the person
  picks one (the theme button in the header).

**Type.**
- Geist for everything people read (`--font-sans`).
- Geist Mono only for code: commands, paths, snapshot names, commit hashes, tokens, YAML (`--font-mono`).
- A person's name, an organization's or a project's is in sans, never mono.
- Headings are never italic, and never in uppercase eyebrows over a heading.
- Sizes are the scale in the tokens (`--text-2xs` to `--text-3xl`). Product text is `--text-base` (14 px); the
  landing page adds `--text-display`.

**Space and shape.**
- The spacing scale is `--space-1` to `--space-24` (4 px steps up to 24, then 32, 40, 48, 64, 80, 96), nothing in
  between.
- Radii: `--radius-sm` (4 px) for pills and options, `--radius` (6 px) for controls and cards, `--radius-lg`
  (10 px) for panels and dialogs.
- One shadow for things that float (`--shadow-pop`: menus, dropdowns, tooltips). Cards sit on rules
  (`--color-rule`), not shadows.

**Motion.**
- `--ease-out` for things that arrive, `--ease-in` for things that leave. Durations are `--dur-fast` (120 ms) and
  `--dur` (200 ms).
- Animate transform and opacity only.
- Motion explains a change (a list opened, a toast arrived). It never only decorates.
- `prefers-reduced-motion` turns movement off.

## Components

One of each, in `frontend/src/components/` (most in `ui.tsx`). A new variant needs a reason in its PR and an entry
here.

| Component | Use | Rules |
|---|---|---|
| Primary button (`.btn-primary`) | The screen's one main action | One per screen or panel. A verb and its object. 34 px; 28 px (`.btn-sm`) in toolbars and table rows |
| Button (`.btn`) | Other actions | Beside the primary, same height |
| Ghost button (`.btn-ghost`) | Cancel, Keep, row actions | Never two that look like primaries |
| Approve (`.btn-approve`) | Approving snapshots | Green, only on review screens |
| Danger (`.btn-danger`), then destructive (`.btn-destructive`) | Removing or deleting | Danger is red text; its confirmation is the filled red destructive button. Asks to confirm only when there's no undo |
| Disabled buttons | An action that can't run yet | A neutral fill (`--color-hover`) with muted ink, whatever the variant, so it never reads as half-active. **(goal, with #411's `Hint`)** It says why, beside it or as a hint ("Enter an email to invite"), or it isn't shown |
| Input (`.input`) | Text | 34 px, the same box as a button. A `Field` gives its label, help and error |
| Select (`Select.tsx`) | Picking one of several values | **(in review: #476)** 34 px or 28 px (`size="sm"`), Radix underneath. CI refuses a native `<select>` in `frontend/` |
| Segmented control (`.seg`) | One of 2 to 6 options shown at once | Replaces radio rows. `.seg-sm` in toolbars. The snapshot's six view modes are two rows of three on a phone |
| Range (`OpacityPick`) | A value along a scale, set by dragging | A label, a (?) and the value beside it in tabular figures, which holds the width of its longest (`100%`). The onion skin's opacity, for now the only one |
| Help (`Help`) | What a setting or a column means | A "?" beside the label. **(in review: #411)** Radix tooltips app-wide (`Tooltip`, `Hint`), replacing `title` attributes |
| Pill (`Pill`, `StatePill`, `ReviewPill`) | A state: changed, added, removed, approved, waiting | Sans, soft fill, `--text-xs`. A pill and its row's text never say the same thing |
| Card and table (`.table-wrap`) | Lists of builds, snapshots, members, tokens | Rule border, `--radius`, no shadow. A table scrolls sideways in its own box on a phone |
| Code block (`CodeBlock`, `CopyButton`) | A command or a config to copy | Mono, with a copy button. The only place mono sits on a first-run screen |
| Toast (`toast()`, `toastFailed`) | One short confirmation that outlives a navigation ("Deleted web"), or why a click's action failed | A failed action's reason goes here, never into the row it came from. A form's errors stay at their fields |
| Empty (`Empty`), Skeleton, ErrorBox | The states of a list | Below |

## Limits

- **Navigation:** breadcrumbs (organization / project / build), a project's tabs (Builds, Settings, Tokens), and the
  account menu. A new screen goes under one of those; nothing adds a sidebar or a fourth tab without a reason here.
- **One primary action per screen**, and on the review screen one keyboard path through it (the shortcut help, `?`).
- **The review screen** fits a snapshot's base, head and diff at 1440x900 without scrolling past the review bar.
- **`visualci --help`** fits one 80x24 screen.
- **Controls keep their place** when a state changes, so a second click never lands on something else. A button
  stays while it's on (pressed), a changing label holds the width of its longest (`SteadyLabel`), a loading button
  keeps its width under the spinner, and a hint shows in a place held for it.

## First-run and empty states

- **The moment of value is the first visual diff on the person's own pull request.** Target: under 7 steps from
  sign-up to it, counting the coding-agent path (MCP server and skill) and the CI path separately.
- **The baseline** is the stranger run-through (sc-11121; phase 1, 8 Dec 2026: 18 steps before the first sign-in on
  the coding-agent path and 11 on the GitHub Actions path, with about 15 and 12 more after it, from the docs). A
  change to the first run gives both paths' numbers against it.
- **A first screen is never empty when we can avoid it.** A new account opens on its organization with the setup
  checklist, not a blank list.
- **An empty state is**, in this order:
  - a one-sentence headline saying what will appear here, in the reader's words ("No builds yet");
  - at most one line saying how to fill it;
  - one primary action, or the one command to run, in a code block with a copy button.
  Nothing else: no feature list, at most one "Learn how" link to the docs.
- **Loading is a skeleton of the real rows** (`Skeleton`), never a spinner over a blank panel.
- **An error says what happened and the one thing to do** (`ErrorBox`). **(goal: a Retry button where retrying makes
  sense; `ErrorBox` has none yet)**
- **Every state is in the screenshot suite** (`scripts/screenshots`) next to the full demo, at 1440 and 390, light
  and dark, and VisualCI reviews it on every PR.

## Feedback, honesty and trust

VisualCI is a product of waits: builds receiving, PDFs rendering, comparisons running. What a screen says while it
waits, and after, is where people decide whether to trust it. (After Fleetlayer's DESIGN.md, which credits Orca's UX
rules.)

- **Feedback matches the wait.** Under 100 ms, nothing. Up to a second, the control disables. Longer, a spinner and
  words saying what's happening. Past about 10 s, progress and a way to stop or leave ("Comparing 12 of 40
  snapshots"), and the page can be left: the work goes on, and the build page shows where it got to.
- **Never claim more than happened.** "Approving…", then "Approved" only once the server says so. On a failure, the
  reason and Retry, and the control goes back to how it was.
- **Missing data shows how to get it.** A build with nothing to compare against says why (a first build, a new
  branch) and what to do (approve this one to make it the baseline).
- **A token or a permission is shown exactly as granted, once:** its scope in plain words, the secret only at creation,
  with a copy button.
- **Numbers are real.** Counts, credits and usage come from the server, never estimated on the page.

## Landing page and docs: crafted, not decorated

The landing page sells, and can carry more craft than product screens, but every piece serves its one promise:
real snapshots and diffs composed with care, backgrounds from the tokens, motion that shows the review flow and plays
once. Load the `page-craft` skill before redesigning it, and `copywriting` for its words.

Proof is only what's true. The "Used in CI by" row names projects that send VisualCI builds from their CI, one quiet
row, with a GitHub star count only from 1k (read when the site is built). It stays hidden until the list
(`frontend/content/trusted-by.json`) has a project from outside our team, and a company's logo appears only with its
permission. No "loved by thousands", no made-up numbers.

## Surfaces

- **The app.** These tokens and components. `scripts/screenshots/checks.mjs` checks behaviour in a real browser (no
  page wider than a phone, the header in place when a dropdown opens), and VisualCI reviews every screen on every PR.
- **The landing page and docs.** The same tokens, with display sizes. Docs pages are Markdown in
  `frontend/content/`; a page with `skill:` front matter is also an agent skill (`plugin/skills/`).
- **PR comments and checks.** The same words and states as the app: changed, added, removed, waiting for review.
- **Emails.** The app's palette and type, one action each.
- **The CLI and the MCP server.** Name things the way the screens do. The MCP tools' descriptions are product copy
  too: an agent reads them the way a person reads a label.

## The checklist

Run it before calling anything a person sees done, and say in the PR that you did:

1. One idea: its purpose fits in one sentence, and that sentence is its headline.
2. One primary action, and it's obvious.
3. The first-run states (empty, one item, loading, error) are designed and in the screenshot suite.
4. The reader's words: nothing from the "Not" column on a screen a newcomer sees.
5. One string on every surface: app, PR comment, email, CLI, MCP.
6. Counted: steps, fields, waits and new words are in the PR, and none grew.
7. Subtracted: the PR says what was removed.
8. Within the limits above: one of each component, mono only for code, tokens by name.
9. The real product is the picture.
10. Looked at, not assumed: every screenshot at 390 and 1440, light and dark, including open dropdowns and menus.
11. Held next to a reference (the same kind of screen from a product that does it well), with the difference noted.
12. Reviewed by someone other than the builder before it merges: the design reviewer (`fleetlayer craftsman@agents`)
    or the VisualCI coordinator, with the PR's VisualCI build.

## Review

- **The design reviewer** looks at each change people can see before it merges. Send it the PR, its preview and the
  screenshots; it answers with an approval or a punch list. Nathan's own words about a screen stand over this file:
  point out a conflict instead of changing what he asked for.
- **Design skills:** `product-taste` first; `hallmark` (audit mode for an existing screen, which reads this file);
  `minimalist-ui` for product screens; `copywriting` for new words and `copy-editing` for existing ones.
