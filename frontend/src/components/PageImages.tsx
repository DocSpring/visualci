// A snapshot's page shown in each view (one side, side by side, diff, slider) at the page's zoom, with its regions
// and comment pins.
import { createContext, useContext, useState, type CSSProperties, type ReactNode, type SyntheticEvent } from 'react'
import type { PageRow } from '../api/types'
import { Pins } from './Comments'
import { PresignedImg } from './PresignedImg'
import { Overlays, type Highlight } from './Regions'
import { SourceRects } from './SourceRects'
import { SliderStage } from './SliderStage'
import { Help, type Tone } from './ui'
import { pageWords } from '../lib/pageLabels'
import type { SnapshotMode as Mode } from '../lib/snapshotModes'
import { ZoomContext, captureScale, shotWidth, shotWidthOn, useZoomClick } from '../lib/zoom'
import { LOCAL } from '../lib/local'

function Frame({ label, children, tone }: { label: string; children: ReactNode; tone?: Tone }) {
  return (
    <figure className="frame">
      {label && <figcaption><span className="frame-label" data-tone={tone}>{label}</span></figcaption>}
      {children}
    </figure>
  )
}

/** The two sides' names: a hosted build compares with the baseline; `visualci review` compares the new files with the
 * references committed to the repository, the word its docs and folder use. */
export const OLD = LOCAL ? 'Reference' : 'Baseline'
export const NEW = LOCAL ? 'New' : 'This build'

/** What the old side is called: the baseline ("Base"), or the previous build while comparing with it. */
export const OldSide = createContext(OLD)

/**
 * The onion skin's opacity (sc-12364): how much of this build shows over the baseline, in percent, shared by every page
 * of the snapshot so one control (`OpacityPick`) sets them all.
 */
export const OnionOpacity = createContext<{ opacity: number; setOpacity: (v: number) => void }>({
  opacity: 50,
  setOpacity: () => {},
})

function Missing({ text }: { text: string }) {
  return <div className="missing">{text}</div>
}

type Size = [number, number]

/** The larger of two sizes, in each direction: the canvas a diff or a slider draws both versions on. */
const canvasOf = (a?: Size | null, b?: Size | null): Size | undefined =>
  a && b ? [Math.max(a[0], b[0]), Math.max(a[1], b[1])] : (a ?? b ?? undefined)

/**
 * One image of a page at the page's zoom: never larger than its own size (its pixels over its capture scale), fitted
 * to the screen by default, and scrolling sideways in its column when zoomed past it. Click it to zoom in or out.
 * Until its size is known it shows at its own pixel size, at most the column's width.
 */
function Shot({
  size,
  scale,
  children,
  zoomable = true,
  canvas,
}: {
  size: Size | undefined
  scale: number
  children: ReactNode
  zoomable?: boolean
  /** The canvas it shares with the other side's image, when their sizes differ: both then show at one scale. */
  canvas?: Size
}) {
  const { zoom } = useContext(ZoomContext)
  const zoomClick = useZoomClick()
  const width = size ? shotWidthOn(size, canvas, scale, zoom) : undefined
  return (
    <div className="shot-scroll" data-zoom={zoom}>
      <span
        className="shot"
        data-sized={width ? true : undefined}
        data-zoomable={zoomable && width ? zoom : undefined}
        data-own-width={size ? size[0] / scale : undefined}
        style={width ? { width: zoom === 'fit' ? `min(100%, ${width})` : width } : undefined}
        onClick={zoomable && width ? zoomClick : undefined}
      >
        {children}
      </span>
    </div>
  )
}

/** The grid's columns for these images: each at most as wide as its image is shown, centred, so two phone screenshots
 *  sit side by side at about phone size instead of each filling half the page. */
function columns(widths: (string | undefined)[]): CSSProperties | undefined {
  if (widths.some((w) => !w)) return undefined
  return { '--cols': widths.map((w) => `minmax(0, ${w})`).join(' ') } as CSSProperties
}

/**
 * One side's comment pins over a diff or slider canvas: a layer the size of that side's image within the canvas, so a
 * pin is in that image's own pixels whichever view it's drawn in. `clip` hides the part past the slider's divider, and
 * presses there go to the other side's layer.
 */
function SidePins({ page, side, size, canvas, clip }: { page: number; side: 'base' | 'head'; size?: Size | null; canvas?: Size; clip?: string }) {
  if (!size || !canvas) return null
  return (
    <span
      className="pins-layer"
      data-side={side}
      style={{ width: `${(size[0] / canvas[0]) * 100}%`, height: `${(size[1] / canvas[1]) * 100}%`, clipPath: clip }}
    >
      <Pins page={page} side={side} size={size} />
    </span>
  )
}

export function PageImages({
  page: p,
  mode,
  highlight,
  onExpired,
  name,
  kind,
  alone,
}: {
  page: PageRow
  mode: Mode
  highlight: Highlight
  onExpired: () => void
  name: string
  kind: string
  /** The snapshot has pages on one side only: show the side this page has, without the empty one */
  alone?: boolean
}) {
  const old = useContext(OldSide)
  const { zoom } = useContext(ZoomContext)
  const scale = captureScale(name)
  // Sizes come from the server, else from the images once they load.
  const [loaded, setLoaded] = useState<{ base?: Size; head?: Size }>({})
  const note = (side: 'base' | 'head') => (e: SyntheticEvent<HTMLImageElement>) => {
    const img = e.currentTarget
    setLoaded((l) => (l[side] ? l : { ...l, [side]: [img.naturalWidth, img.naturalHeight] }))
  }
  const baseSize = p.base_size ?? loaded.base
  const headSize = p.head_size ?? loaded.head
  // Side by side, a page that changed size shows both versions at one scale, as the slider and diff do.
  const pair = baseSize && headSize ? canvasOf(baseSize, headSize) : undefined
  const width = (size?: Size, on?: Size) => (size ? shotWidthOn(size, on, scale, zoom) : undefined)

  if (p.expired) {
    return (
      <div className="frames frames-one">
        <Frame label={p.op === 'unchanged' ? 'Unchanged' : 'Changed'}>
          <div className="missing">
            Images deleted{' '}
            <Help label="Why were these deleted?">Images are kept for 90 days, apart from current baselines.</Help>
          </div>
        </Frame>
      </div>
    )
  }
  // Each side's image; `on` is the canvas the two share side by side, so they show at one scale there.
  const base = (on?: Size) =>
    p.base_url ? (
    <Shot size={baseSize} scale={scale} canvas={on}>
      <PresignedImg src={p.base_url} draggable={false} alt={`${name}, ${old.toLowerCase()}${pageWords(p, kind)}`} loading="lazy" onExpired={onExpired} onLoad={note('base')} />
      <Overlays page={p} style={highlight} size={baseSize} side="base" />
      <Pins page={p.position} side="base" size={p.base_size} />
    </Shot>
  ) : (
    <Missing text={kind === 'image' ? 'Not in the base build.' : 'No page here in the base build: this page was inserted.'} />
  )
  const head = (on?: Size) =>
    p.head_url ? (
    <Shot size={headSize} scale={scale} canvas={on}>
      <PresignedImg src={p.head_url} draggable={false} alt={`${name}, this build${pageWords(p, kind)}`} loading="lazy" onExpired={onExpired} onLoad={note('head')} />
      <Overlays page={p} style={highlight} size={headSize} />
      <SourceRects size={headSize} highlight={highlight} />
      <Pins page={p.position} side="head" size={p.head_size} />
    </Shot>
  ) : (
    <Missing text={kind === 'image' ? 'Not in this build.' : 'No page here in this build: this page was removed.'} />
  )
  const one = (size: Size | undefined, frame: ReactNode) => (
    <div className="frames frames-one" style={columns([width(size)])}>
      {frame}
    </div>
  )

  // The image as it is: the snapshot's and the page's pills already say nothing changed (or, for a PDF that changed
  // but draws the same pixels, what did)
  if (p.op === 'unchanged') return one(headSize, <Frame label="">{head()}</Frame>)
  // A snapshot with pages on one side only (the page says which above them): the side it has, alone
  if (alone) return p.head_url ? one(headSize, <Frame label="">{head()}</Frame>) : one(baseSize, <Frame label="">{base()}</Frame>)

  // One version: the baseline as it was for this build, or this build's. An added page has no baseline and a removed
  // one no new version, so they show the side they have.
  if ((mode === 'base' && p.base_url) || (mode === 'head' && !p.head_url && p.base_url)) {
    return one(baseSize, <Frame label={old === 'Baseline' ? 'Baseline at that time' : old}>{base()}</Frame>)
  }
  if ((mode === 'head' && p.head_url) || (mode === 'base' && !p.base_url && p.head_url)) {
    return one(
      headSize,
      <Frame label={NEW} tone="accent">
        {head()}
      </Frame>,
    )
  }

  const bothSides = !!(p.base_url && p.head_url)
  const canvas = canvasOf(baseSize, headSize)

  if (mode === 'diff' && bothSides) {
    return one(
      canvas,
      <Frame label="Diff" tone="changed">
        {p.overlay_url ? (
          <Shot size={canvas} scale={scale}>
            <PresignedImg src={p.overlay_url} draggable={false} alt={`${name}, diff${pageWords(p, kind)}`} loading="lazy" onExpired={onExpired} />
            <Overlays page={p} style={highlight} />
            {/* The diff is drawn in this build's coordinates: new comments go on this build's image. */}
            <SidePins page={p.position} side="base" size={baseSize} canvas={canvas} />
            <SidePins page={p.position} side="head" size={headSize} canvas={canvas} />
          </Shot>
        ) : (
          <Missing text={kind === 'image' ? 'No diff image. Use side by side.' : 'No diff image for this page. Use side by side.'} />
        )}
      </Frame>,
    )
  }

  if ((mode === 'slider' || mode === 'onion') && bothSides) {
    return (
      <Slider
        page={p}
        highlight={highlight}
        onExpired={onExpired}
        name={name}
        scale={scale}
        base={baseSize}
        head={headSize}
        onLoad={note}
        onion={mode === 'onion'}
      />
    )
  }

  return (
    // A page only one side has (inserted or removed): the empty side takes the other's width, so the pair stays centred.
    <div className="frames" style={columns([width(baseSize, pair) ?? width(headSize), width(headSize, pair) ?? width(baseSize)])}>
      <Frame label={old} tone={p.op === 'removed' ? 'removed' : undefined}>
        {base(pair)}
      </Frame>
      <Frame label={p.op === 'inserted' ? `${NEW}, inserted` : NEW} tone={p.op === 'inserted' ? 'added' : 'accent'}>
        {head(pair)}
      </Frame>
    </div>
  )
}

/**
 * The new version over the old on one canvas. Slider: a divider to drag between them. Onion skin (sc-12364): the new
 * version at the opacity the review bar sets (`OpacityPick`), with nothing drawn over the two images: no regions, no
 * pins, no divider.
 */
function Slider({
  page: p,
  highlight,
  onExpired,
  name,
  scale,
  base,
  head,
  onLoad,
  onion,
}: {
  page: PageRow
  highlight: Highlight
  onExpired: () => void
  name: string
  scale: number
  base: Size | undefined
  head: Size | undefined
  onLoad: (side: 'base' | 'head') => (e: SyntheticEvent<HTMLImageElement>) => void
  onion: boolean
}) {
  const old = useContext(OldSide)
  const { zoom } = useContext(ZoomContext)
  const { opacity } = useContext(OnionOpacity)
  // A resized page or screenshot: both images sit top-left on a canvas the size of the larger one, at one scale, so
  // the line compares like with like; the area one of them doesn't cover shows as a checkerboard.
  const canvas = base && head ? canvasOf(base, head) : undefined
  const resized = !!(base && head && (base[0] !== head[0] || base[1] !== head[1]))
  // Each image at its share of the canvas's width, pinned top-left; until the sizes are known, the base sets the height.
  const place = (size: Size | undefined): CSSProperties =>
    canvas && size
      ? { position: 'absolute', top: 0, left: 0, width: `${(size[0] / canvas[0]) * 100}%`, height: 'auto' }
      : { width: '100%' }
  const width = canvas ? shotWidth(canvas, scale, zoom) : undefined
  const stageStyle: CSSProperties = {
    ...(canvas ? { aspectRatio: `${canvas[0]} / ${canvas[1]}` } : {}),
    ...(width ? { width: zoom === 'fit' ? `min(100%, ${width})` : width } : {}),
  }
  const baseImg = (
    <PresignedImg src={p.base_url!} alt={`${name}, ${old.toLowerCase()}`} draggable={false} onExpired={onExpired} onLoad={onLoad('base')} className="slider-img" style={place(base)} />
  )
  const headImg = (
    <PresignedImg src={p.head_url!} alt={`${name}, this build`} draggable={false} onExpired={onExpired} onLoad={onLoad('head')} className="slider-img" style={place(head)} />
  )
  return (
    <div className="frames frames-one" style={columns([width])}>
      <figure className="frame">
        <figcaption>
          <span className="frame-label" data-tone="accent">
            {onion ? `${NEW} over the ${old.toLowerCase()}` : `${old} | ${NEW}`}
          </span>
          {resized && base && head && (
            <span className="muted mono slider-sizes">
              {base[0]}×{base[1]} → {head[0]}×{head[1]}
            </span>
          )}
        </figcaption>
        <div className="shot-scroll" data-zoom={zoom}>
          {onion ? (
            <span className={['shot', 'onion-stage', resized && 'slider-resized'].filter(Boolean).join(' ')} style={stageStyle}>
              {baseImg}
              <span className="slider-top" style={{ opacity: opacity / 100 }}>
                {headImg}
              </span>
            </span>
          ) : (
          <SliderStage
            label={`Divider between the ${old.toLowerCase()} and this build`}
            className={resized ? 'slider-resized' : undefined}
            style={stageStyle}
            base={baseImg}
            head={headImg}
          >
            {(pos) => (
              <>
                <Overlays page={p} style={highlight} />
                {/* Each side's pins show, and take presses, on its own side of the divider: a comment goes on the image
                    where the press starts, and on the line counts as this build. */}
                <SidePins
                  page={p.position}
                  side="base"
                  size={base}
                  canvas={canvas}
                  clip={!base || !canvas ? 'inset(0 100% 0 0)' : `inset(0 ${100 - Math.min(100, pos / (base[0] / canvas[0]))}% 0 0)`}
                />
                <SidePins
                  page={p.position}
                  side="head"
                  size={head}
                  canvas={canvas}
                  clip={!head || !canvas ? undefined : `inset(0 0 0 ${Math.min(100, pos / (head[0] / canvas[0]))}%)`}
                />
              </>
            )}
          </SliderStage>
          )}
        </div>
      </figure>
    </div>
  )
}
