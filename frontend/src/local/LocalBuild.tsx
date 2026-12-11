// `visualci review`'s build header: what the build page shows in the local build in place of a hosted build's number,
// meta line and baseline wording. The run is the working tree's, compared with the references committed beside it.
import { ArrowBendDownRightIcon } from "@phosphor-icons/react";
import type { BuildDetail } from "../api/types";
import { CopyButton, Help } from "../components/ui";
import { plural, shortSha } from "../lib/format";

/** The title: the branch and commit under review, or the branch's uncommitted changes. */
export function LocalTitle({ build }: { build: BuildDetail }) {
  if (build.local?.dirty) return <>Uncommitted changes on {build.branch}</>;
  return (
    <>
      {build.branch} <span className="muted">·</span>{" "}
      <span className="mono">{shortSha(build.commit_sha)}</span>
    </>
  );
}

/** The meta line: what the run is compared with (the title already names the branch). */
export function LocalMeta({ build }: { build: BuildDetail }) {
  return (
    <div className="build-meta">
      <span className="meta-item">
        <ArrowBendDownRightIcon size={15} aria-hidden />
        <span>
          against <span className="mono">{build.local?.against}</span>
        </span>
      </span>
    </div>
  );
}

/** After approving: the files are only staged, so say what's left to do, with the commit command shown and copyable. */
export function StagedNotice({ build }: { build: BuildDetail }) {
  const staged = build.local?.staged ?? [];
  if (!staged.length) return null;
  const command = 'git commit -m "Update visual references"';
  return (
    <div className="notice staged-notice" role="status">
      <p>
        Staged {plural(staged.length, "file")} in <span className="mono">{build.local?.references}</span>. Commit{" "}
        {staged.length === 1 ? "it" : "them"} with your change.
        <Help label="Which files?">
          {staged.map((file) => (
            <span key={file} className="mono">
              {file}
              <br />
            </span>
          ))}
        </Help>
      </p>
      <span className="staged-command">
        <code className="mono">{command}</code>
        <CopyButton text={command} name={`Copy ${command}`} />
      </span>
    </div>
  );
}

/** The Approve all help: approving writes files here, not a baseline on a server. */
export const LOCAL_APPROVE_HELP =
  "Approving makes the new files the references and stages them in git. Rejected snapshots are listed when you stop visualci review, which then exits 1.";
