// Local VisualCI's pull request comment, as `visualci comment` writes it for a run of the GitHub Action in local mode,
// drawn the way GitHub shows a comment: its Markdown through marked (GitHub-flavoured, HTML kept, as GitHub keeps
// the comment's <img>, <sub> and <code>), with GitHub's comment styles. report-shots.mjs shoots it as
// `local-comment/pull-request/635-light-2x.png`, and that screenshot is the docs' frontend/public/docs/local/comment.png,
// so the docs show the comment's real wording.
import { spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { marked } from 'marked'

/** Where the comment says its images are: the browser is answered from the folder `visualci comment` wrote. */
const IMAGES = 'https://visualci-images.test/pr-28'
/** The run the comment links, numbered as a workflow's run. */
const RUN = 'https://github.com/acme/my-app/actions/runs/12345678'

/** The styles GitHub gives a comment's Markdown, as far as the comment uses them. */
const GITHUB = `
  * { box-sizing: border-box; }
  body { margin: 0; background: #fff; }
  .comment { padding: 16px 32px 24px; color: #1f2328; font: 16px/1.5 -apple-system, BlinkMacSystemFont, "Segoe UI",
    "Noto Sans", Helvetica, Arial, sans-serif; overflow-wrap: break-word; }
  h3 { font-size: 1.25em; font-weight: 600; line-height: 1.25; margin: 24px 0 16px; }
  p, table { margin: 0 0 16px; }
  a { color: #0969da; text-decoration: underline; text-underline-offset: .2rem; }
  table { border-collapse: collapse; border-spacing: 0; display: block; width: max-content; max-width: 100%; }
  th, td { padding: 6px 13px; border: 1px solid #d1d9e0; }
  th { font-weight: 600; }
  tr { background: #fff; border-top: 1px solid #d1d9e0b3; }
  tr:nth-child(2n) { background: #f6f8fa; }
  img { max-width: 100%; box-sizing: content-box; background: #fff; }
  code { padding: .2em .4em; margin: 0; font-size: 85%; white-space: break-spaces; background: #818b981f;
    border-radius: 6px; font-family: ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas, "Liberation Mono",
    monospace; }
  sub { font-size: 75%; line-height: 0; vertical-align: baseline; }
`

/** Writes the comment for the verified run in `root` (`visualci comment`, as the action runs it) into `dir`: its
 * Markdown and its images. */
export function writeComment(cli, root, env, dir, fail) {
  const args = ['comment', '--out', dir, '--images-url', IMAGES, '--project', 'acme/my-app', '--number', '28']
  const done = spawnSync(cli, [...args, '--run-url', RUN], { cwd: root, env, encoding: 'utf8' })
  if (done.status !== 0) fail(`visualci comment (${done.status}): ${done.stderr}`)
  return readFileSync(join(dir, 'comment.md'), 'utf8')
}

/** Opens the comment in `dir` in `page`, drawn as GitHub draws it, its images answered from `dir/images`. */
export async function showComment(page, dir, markdown) {
  await page.route(`${IMAGES}/**`, (route) => {
    const path = new URL(route.request().url()).pathname.split('/').slice(2).join('/')
    return route.fulfill({ path: join(dir, 'images', path), contentType: 'image/png' })
  })
  const body = marked.parse(markdown, { gfm: true, async: false })
  await page.setContent(`<!doctype html><html><head><style>${GITHUB}</style></head><body>
    <div class="comment">${body}</div></body></html>`)
  await page.waitForFunction(() => [...document.images].every((i) => i.complete && i.naturalWidth > 0), null, {
    timeout: 15_000,
  })
}
