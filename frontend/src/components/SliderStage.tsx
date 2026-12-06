import { useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react'
import { CaretLeftIcon, CaretRightIcon } from '@phosphor-icons/react'

/**
 * Two versions of an image on top of each other, compared by dragging. Swipe: the new version shows right of a
 * divider, and pressing anywhere on the image moves the divider there and drags it. Fade: the same drag sets how much
 * of the new version shows. While a comment is being placed (a layer with `data-placing`), a press there makes the
 * comment instead, and the divider moves by its handle. Arrow keys move it in steps when it has focus (Shift for
 * bigger steps, Home and End to the ends).
 */
export function SliderStage({
  base,
  head,
  fade = false,
  label,
  className,
  style,
  children,
}: {
  /** The old version, which sets the stage's size. */
  base: ReactNode
  /** The new version, laid over it. */
  head: ReactNode
  fade?: boolean
  /** What the control is for screen readers: "Divider between the baseline and this build". */
  label: string
  className?: string
  style?: CSSProperties
  /** More layers over both (changed regions, comment pins), given the divider's position in percent. */
  children?: ReactNode | ((pos: number) => ReactNode)
}) {
  const [pos, setPos] = useState(50)
  const stage = useRef<HTMLSpanElement>(null)
  // Set by a press that drags the divider, not by one that places a comment.
  const dragging = useRef(false)
  const moveTo = (clientX: number) => {
    const r = stage.current?.getBoundingClientRect()
    if (!r || r.width === 0) return
    setPos(clamp(((clientX - r.left) / r.width) * 100))
  }
  const onPointerDown = (e: PointerEvent<HTMLSpanElement>) => {
    if (e.button !== 0) return
    // While a comment is being placed, a press on the image makes the comment; the handle still drags the divider.
    const target = e.target as Element
    if (!target.closest('.slider-handle') && target.closest('[data-placing], button, a')) return
    e.preventDefault()
    dragging.current = true
    // Focus for the arrow keys, without the keyboard focus ring a mouse press doesn't need.
    e.currentTarget.focus({ preventScroll: true, focusVisible: false } as FocusOptions)
    try {
      // Keep the drag ours when the pointer leaves the image.
      e.currentTarget.setPointerCapture(e.pointerId)
    } catch {
      // Not every pointer can be captured; the drag still works over the image.
    }
    moveTo(e.clientX)
  }
  const onPointerMove = (e: PointerEvent<HTMLSpanElement>) => {
    if (dragging.current) moveTo(e.clientX)
  }
  const stop = () => {
    dragging.current = false
  }
  const onKeyDown = (e: KeyboardEvent<HTMLSpanElement>) => {
    const step = e.shiftKey ? 10 : 2
    const to =
      e.key === 'ArrowLeft' || e.key === 'ArrowDown'
        ? pos - step
        : e.key === 'ArrowRight' || e.key === 'ArrowUp'
          ? pos + step
          : e.key === 'Home'
            ? 0
            : e.key === 'End'
              ? 100
              : null
    if (to === null) return
    e.preventDefault()
    e.stopPropagation()
    setPos(clamp(to))
  }
  return (
    <span
      ref={stage}
      className={['shot', 'slider-stage', className].filter(Boolean).join(' ')}
      style={style}
      data-fade={fade || undefined}
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-orientation="horizontal"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(pos)}
      aria-valuetext={fade ? `${Math.round(pos)}% of the new version` : `Divider at ${Math.round(pos)}%`}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={stop}
      onPointerCancel={stop}
      onLostPointerCapture={stop}
      onKeyDown={onKeyDown}
      onDragStart={(e) => e.preventDefault()}
    >
      {base}
      <span className="slider-top" style={fade ? { opacity: pos / 100 } : { clipPath: `inset(0 0 0 ${pos}%)` }}>
        {head}
      </span>
      {typeof children === 'function' ? children(pos) : children}
      {/* Moved by a transform, as the new version is by its clip-path, so the line keeps up with it: `left` would
          lay out and repaint a line as tall as the page at each step, in whole pixels. */}
      <span className="slider-rail" aria-hidden>
        <span className="slider-track" style={{ transform: `translateX(${pos}%)` }}>
          <span className="slider-line" data-fade={fade || undefined}>
            <span className="slider-handle">
              <CaretLeftIcon size={12} weight="bold" />
              <CaretRightIcon size={12} weight="bold" />
            </span>
          </span>
        </span>
      </span>
    </span>
  )
}

const clamp = (v: number) => Math.min(100, Math.max(0, v))
