import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { FileDashedIcon, LockSimpleIcon } from "@phosphor-icons/react";
import type { SnapshotRow } from "../api/types";
import { n } from "../lib/format";
import { isEmpty, isEncrypted } from "./RenderWarning";
import { PresignedImg } from "./PresignedImg";
import { Help, Pill, toleranceHint } from "./ui";

const formatGlyph = { json: "{ }", html: "</>", text: "Aa" } as const;

/**
 * Unchanged snapshots a build page keeps in view, apart from the rest: those within `max_changed`, and, when the build
 * has a visualci.yml change to review, those its threshold or masks hide. Each is a stat cell and a group.
 */
export function keptGroups(unchanged: SnapshotRow[], configChanged: boolean) {
  const tolerated = unchanged.filter((s) => s.within_tolerance != null);
  const hidden = configChanged
    ? unchanged.filter((s) => s.hidden && s.within_tolerance == null)
    : [];
  const groups = [
    {
      id: "group-tolerance",
      tone: "info",
      stat: "within tolerance",
      title: "Within tolerance",
      list: tolerated,
      help: (
        <>
          These changed by no more than the project&rsquo;s or
          visualci.yml&rsquo;s max_changed, so they aren&rsquo;t changes to
          review. They&rsquo;re compared with the approved image, so small
          changes can&rsquo;t add up.
        </>
      ),
    },
    {
      id: "group-hidden",
      tone: "neutral",
      stat: "hidden",
      title: "Hidden by visualci.yml",
      list: hidden,
      help: (
        <>
          They differ from the baseline, but this build&rsquo;s threshold or
          masks hide it.
        </>
      ),
    },
  ] as const;
  const rest = unchanged.filter(
    (s) => !tolerated.includes(s) && !hidden.includes(s),
  );
  return { groups: groups.filter((g) => g.list.length > 0), rest };
}

/** One of [`keptGroups`]: its title, what it means, and its thumbnails. */
export function KeptGroup({
  group,
  ...grid
}: { group: ReturnType<typeof keptGroups>["groups"][number] } & Omit<
  Parameters<typeof ThumbGrid>[0],
  "list"
>) {
  return (
    <section id={group.id} className="snap-group">
      <h2 className="group-title">
        {group.title} <span className="muted mono">{group.list.length}</span>
        <Help>{group.help}</Help>
      </h2>
      <ThumbGrid list={group.list} {...grid} />
    </section>
  );
}

/** What hid an unchanged snapshot's difference, as its tile says it. */
const hiddenLabel = {
  masked: "masked",
  within_threshold: "within threshold",
  not_compared: "not compared",
} as const;

/** Snapshots as a grid of thumbnails, each linking to its page; a hidden one says what hid it, and one within
 * tolerance how many pixels it let through. */
export function ThumbGrid({
  list,
  org,
  project,
  number,
  onExpired,
}: {
  list: SnapshotRow[];
  org: string;
  project: string;
  number: number;
  onExpired: () => void;
}) {
  return (
    <ul className="thumb-grid">
      {list.map((s) => (
        <li key={s.id}>
          <Link
            to="/$org/$project/builds/$number/snapshots/$id"
            params={{ org, project, number, id: s.id }}
            className="thumb-tile"
          >
            {s.kind === "text" ? (
              <TextThumb s={s} />
            ) : isEncrypted(s.warning) ? (
              <EncryptedThumb />
            ) : isEmpty(s.warning) ? (
              <EmptyThumb />
            ) : (
              <ImageThumb s={s} onExpired={onExpired} />
            )}
            <span className="mono thumb-name" title={s.name}>
              {s.name}
            </span>
            {/* Left out by `pages`: the snapshot page's neutral pill, since it's neither a warning nor a link */}
            {s.hidden && (
              <Pill tone={s.hidden === "not_compared" ? "neutral" : "info"}>
                {hiddenLabel[s.hidden]}
              </Pill>
            )}
            {s.within_tolerance != null && (
              <span title={toleranceHint(s.max_changed)}>
                <Pill tone="info">
                  within tolerance · {n(s.within_tolerance)} px
                </Pill>
              </span>
            )}
          </Link>
        </li>
      ))}
    </ul>
  );
}

/** A snapshot's image thumbnail: its average colour until the image loads (sc-10575), so a dark screenshot doesn't
 * flash the page's colour first; once loaded, the image alone (a transparent one shows the page through, as before). */
export function ImageThumb({
  s,
  large,
  onExpired,
}: {
  s: SnapshotRow;
  large?: boolean;
  onExpired: () => void;
}) {
  const [loaded, setLoaded] = useState<string | null>(null);
  const url = s.thumbnail_url;
  const color =
    url && loaded !== url ? (s.thumbnail_color ?? undefined) : undefined;
  return (
    <span
      className={large ? "thumb thumb-lg" : "thumb"}
      style={color ? { backgroundColor: color } : undefined}
    >
      {url && (
        <PresignedImg
          src={url}
          alt=""
          loading="lazy"
          onExpired={onExpired}
          onLoad={() => setLoaded(url)}
        />
      )}
    </span>
  );
}

/** Text snapshots have no image: a tile with the format in its place. */
export function TextThumb({ s, large }: { s: SnapshotRow; large?: boolean }) {
  const format = s.format ?? "text";
  return (
    <span
      className={`thumb thumb-text${large ? " thumb-lg" : ""}`}
      data-format={format}
      aria-hidden
    >
      <span className="mono">{formatGlyph[format]}</span>
    </span>
  );
}

/** A PDF with no pages at all: a dashed page in place of an image. */
export function EmptyThumb({ large }: { large?: boolean }) {
  return (
    <span className={`thumb thumb-text${large ? " thumb-lg" : ""}`} aria-hidden>
      <FileDashedIcon size={large ? 22 : 18} />
    </span>
  );
}

/** An encrypted PDF has no pages to show: a lock in place of an empty page (sc-10424). */
export function EncryptedThumb({ large }: { large?: boolean }) {
  return (
    <span className={`thumb thumb-text${large ? " thumb-lg" : ""}`} aria-hidden>
      <LockSimpleIcon size={large ? 22 : 18} />
    </span>
  );
}
