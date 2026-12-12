import { pageCountOf } from "../lib/pageLabels";
import { Link } from "@tanstack/react-router";
import {
  CheckIcon,
  FileTextIcon,
  GearSixIcon,
  ImageIcon,
  TextAaIcon,
  XIcon,
} from "@phosphor-icons/react";
import type { useReview } from "../api/hooks";
import type { BuildDetail, SnapshotRow } from "../api/types";
import { Pill, ReviewPill, StatePill } from "./ui";
import { SnapshotHints } from "./SnapshotHints";
import { plural } from "../lib/format";
import {
  approvedElsewhereLabel,
  environmentLabel,
  reviewable,
} from "../lib/review";
import { byStructure, isEmpty, isEncrypted } from "./RenderWarning";
import { EmptyThumb, EncryptedThumb, ImageThumb, TextThumb } from "./Thumbs";
import { Tooltip } from "./Tooltip";

const kindIcon = { document: FileTextIcon, image: ImageIcon, text: TextAaIcon };

/** The build's "visualci.yml" item: its settings could hide changes, so it's reviewed like one. */
export const isConfigItem = (s: Pick<SnapshotRow, "platform">) =>
  s.platform === "visualci";

export const formatLabel = {
  json: "JSON",
  html: "HTML",
  text: "text",
} as const;

/** One snapshot in the build's list: its thumbnail, what changed, its state and review, and approve and reject. */
export function SnapshotItem({
  org,
  project,
  build,
  s,
  onExpired,
  review,
  send,
  canReview,
  held,
}: {
  org: string;
  project: string;
  build: BuildDetail;
  s: SnapshotRow;
  onExpired: () => void;
  review: ReturnType<typeof useReview>;
  send: (v: { action: "approve" | "reject"; snapshot_ids?: string[] }) => void;
  canReview: boolean;
  /** Why approving is held (an open review note on the branch): the ✓ is disabled and says so. */
  held?: string;
}) {
  const KindIcon = kindIcon[s.kind] ?? FileTextIcon;
  const busy = review.isPending && review.variables?.snapshot_ids?.[0] === s.id;
  return (
    <li className="snap-item" data-review={s.review ?? undefined}>
      <Link
        to="/$org/$project/builds/$number/snapshots/$id"
        params={{
          org,
          project,
          number: build.follows?.build ?? build.number,
          id: s.id,
        }}
        className="snap-link"
      >
        {isConfigItem(s) ? (
          <span className="thumb thumb-text thumb-lg" aria-hidden>
            <GearSixIcon size={22} />
          </span>
        ) : s.kind === "text" ? (
          <TextThumb s={s} large />
        ) : isEncrypted(s.warning) ? (
          <EncryptedThumb large />
        ) : isEmpty(s.warning) ? (
          <EmptyThumb large />
        ) : (
          <ImageThumb s={s} large onExpired={onExpired} />
        )}
        <span className="snap-body">
          <span className="snap-name mono">{s.name}</span>
          {s.matched_environment && (
            <span className="snap-sub muted">
              matched {environmentLabel(s.matched_environment)}
            </span>
          )}
          {s.baseline_note && (
            <span className="snap-sub muted">Baseline {s.baseline_note}</span>
          )}
          {s.on_main_unreviewed && (
            <span className="snap-sub muted">
              Already on {build.inherited?.branch ?? "main"}, unreviewed
            </span>
          )}
          {s.matches && (
            <span className="snap-sub snap-elsewhere">
              <CheckIcon size={13} weight="bold" aria-hidden />{" "}
              {s.matches.label[0].toUpperCase() + s.matches.label.slice(1)}
            </span>
          )}
          {s.composed && (
            <span className="snap-sub snap-elsewhere">
              <CheckIcon size={13} weight="bold" aria-hidden />{" "}
              {s.composed.label}
            </span>
          )}
          {s.derived?.state === "settled" && (
            <span className="snap-sub snap-elsewhere">
              <CheckIcon size={13} weight="bold" aria-hidden />{" "}
              {s.derived.label}
            </span>
          )}
          {s.derived && s.derived.state !== "settled" && (
            <span className="snap-sub muted">{s.derived.label}</span>
          )}
          {s.already_on_main && (
            <span className="snap-sub muted">{s.already_on_main.label}</span>
          )}
          {s.approved_elsewhere && (
            <span className="snap-sub snap-elsewhere">
              <CheckIcon size={13} weight="bold" aria-hidden />{" "}
              {approvedElsewhereLabel(s.approved_elsewhere)}
            </span>
          )}
          <span className="snap-sub muted">
            {isConfigItem(s) ? (
              <>
                <GearSixIcon size={13} aria-hidden /> Config change
              </>
            ) : (
              <>
                <KindIcon size={13} aria-hidden />{" "}
                {s.kind === "text" ? formatLabel[s.format ?? "text"] : s.kind}
                {s.platform && <span className="mono"> {s.platform}</span>}
              </>
            )}
            {s.kind === "document" && (
              <span>
                {" "}
                {isEncrypted(s.warning)
                  ? `encrypted, compared by its ${byStructure(s.warning) ? "structure" : "file"}`
                  : isEmpty(s.warning)
                    ? s.state === "changed" && s.base_pages
                      ? `${s.base_pages} → no pages`
                      : "no pages"
                    : s.state === "changed" &&
                        s.base_pages &&
                        s.base_pages !== s.pages
                      ? `${s.base_pages} → ${plural(s.pages, "page")}, ${s.changed_pages} changed`
                      : s.state === "changed"
                        ? pageCountOf({
                            total: s.pages,
                            differ: s.changed_pages,
                            tolerated: s.tolerated_pages,
                            skipped: s.not_compared_pages,
                          })
                        : plural(s.pages, "page")}
              </span>
            )}
          </span>
          {s.kind === "text" &&
          s.state === "changed" &&
          (s.lines_added || s.lines_removed) ? (
            <span className="snap-lines mono">
              {s.lines_added ? (
                <span className="td-add">+{s.lines_added}</span>
              ) : null}
              {s.lines_removed ? (
                <span className="td-del">−{s.lines_removed}</span>
              ) : null}
              <span className="muted">lines</span>
            </span>
          ) : null}
          {s.error && <span className="snap-error">{s.error}</span>}
        </span>
      </Link>
      <span className="snap-side">
        {s.warning && !isEmpty(s.warning) && (
          <Pill tone="neutral" hint={s.warning}>
            {isEncrypted(s.warning) ? "encrypted" : "drawn with a warning"}
          </Pill>
        )}
        <SnapshotHints s={s} />
        <StatePill state={s.state} />
        <ReviewPill review={s.review} />
        {canReview && reviewable(build, s) && (
          <span className="snap-review">
            <Tooltip
              content={
                held ??
                "Approve: this change is intended, and its new image becomes the baseline."
              }
            >
              <button
                type="button"
                className="icon-btn icon-btn-approve"
                aria-pressed={s.review === "approved"}
                aria-label={`Approve ${s.name}`}
                disabled={busy || !!held}
                onClick={() =>
                  send({ action: "approve", snapshot_ids: [s.id] })
                }
              >
                <CheckIcon size={16} weight="bold" />
              </button>
            </Tooltip>
            <Tooltip content="Reject: this change is a mistake, and the build fails its check.">
              <button
                type="button"
                className="icon-btn icon-btn-reject"
                aria-pressed={s.review === "rejected"}
                aria-label={`Reject ${s.name}`}
                disabled={busy}
                onClick={() => send({ action: "reject", snapshot_ids: [s.id] })}
              >
                <XIcon size={16} weight="bold" />
              </button>
            </Tooltip>
          </span>
        )}
      </span>
    </li>
  );
}
