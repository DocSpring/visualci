import { CodeBlock, Help } from './ui'

/** A public project's README badges (sc-8901): the two badges as they are now, and the Markdown that shows them, each
 * linking to the project's builds. The server answers them on this host (`/badge/…`). */
export function ReadmeBadges({ org, project }: { org: string; project: string }) {
  const app = window.location.origin
  const page = `${app}/${org}/${project}`
  const coverage = `${app}/badge/${org}/${project}.svg`
  const status = `${app}/badge/${org}/${project}/status.svg`
  // One per line: a README still shows them side by side, and a phone's code block doesn't wrap one long line.
  const markdown = `[![Visual tests](${coverage})](${page})\n[![Visual tests status](${status})](${page})`
  return (
    <fieldset className="settings-group">
      <legend>
        README badges{' '}
        <Help label="About README badges">
          The snapshots in the default branch’s approved baselines, and whether its newest build passed. Styles and
          HTML are in the docs.
        </Help>
      </legend>
      <p className="readme-badges">
        <img src={coverage} alt="Visual tests: snapshot count" height={20} />
        <img src={status} alt="Visual tests: status" height={20} />
      </p>
      <CodeBlock code={markdown} label="Markdown" wrap />
    </fieldset>
  )
}
