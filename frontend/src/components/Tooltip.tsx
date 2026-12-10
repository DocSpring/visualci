import { createContext, useContext, useRef, useState, type ReactElement, type ReactNode } from 'react'
import * as RadixTooltip from '@radix-ui/react-tooltip'
import { QuestionIcon } from '@phosphor-icons/react'
import './tooltip.css'

/** How long the pointer rests on something before its tooltip opens. Keyboard focus opens it at once. */
const OPEN_DELAY = 400

/** How long after keyboard focus opens a Hint a close is put down to the scroll that focus caused. */
const SCROLL_GRACE = 1000

type Side = 'top' | 'right' | 'bottom' | 'left'

const Shared = createContext(false)

/**
 * One timer for every tooltip under it: once one has opened, moving to the next opens it at once, without the delay
 * again. The app, the landing page and the docs each mount one at their root.
 */
export function TooltipProvider({ children }: { children: ReactNode }) {
  return (
    <RadixTooltip.Provider delayDuration={OPEN_DELAY} skipDelayDuration={300}>
      <Shared.Provider value>{children}</Shared.Provider>
    </RadixTooltip.Provider>
  )
}

/** The shared provider, or a provider of its own for a tooltip rendered outside one (a test, a portal elsewhere). */
function Provided({ children }: { children: ReactNode }) {
  return useContext(Shared) ? <>{children}</> : <TooltipProvider>{children}</TooltipProvider>
}

/** The bubble both kinds share: above the trigger (or wherever there's room), inside the screen, with an arrow. */
function Tip({ content, side }: { content: ReactNode; side: Side }) {
  return (
    <RadixTooltip.Portal>
      <RadixTooltip.Content className="tip" side={side} sideOffset={6} collisionPadding={8}>
        {content}
        <RadixTooltip.Arrow className="tip-arrow" width={10} height={5} />
      </RadixTooltip.Content>
    </RadixTooltip.Portal>
  )
}

/**
 * A tooltip for a control (a button, a link, a toggle): one or two sentences on what it does, shown on hover and on
 * keyboard focus, placed above it (or wherever there's room) and kept inside the screen. Screen readers read it as
 * the control's description. A tap on a phone runs the control, so the control's own label must make sense alone.
 * For something that isn't a control (a pill, a date), use Hint, which also opens on a tap.
 */
export function Tooltip({ content, side = 'top', children }: { content: ReactNode; side?: Side; children: ReactElement }) {
  if (content == null || content === '') return children
  return (
    <Provided>
      <RadixTooltip.Root>
        <RadixTooltip.Trigger asChild>{children}</RadixTooltip.Trigger>
        <Tip content={content} side={side} />
      </RadixTooltip.Root>
    </Provided>
  )
}

/**
 * An explanation of something that isn't a control (a pill, a date, a (?)), which opens on hover, on keyboard focus
 * and on a tap, so phones get it too. The trigger is a button styled to look like its contents; Escape, a tap
 * elsewhere or moving the pointer away closes it. It's a Radix tooltip whose taps and clicks are handled here: a tap
 * toggles it, and a mouse click keeps it open where Radix would close it.
 */
export function Hint({
  content,
  side = 'top',
  label,
  className,
  children,
}: {
  content: ReactNode
  side?: Side
  /** The button's accessible name, when its contents don't give one (an icon). */
  label?: string
  /** In place of `hint`, the class that makes the button look like its contents. */
  className?: string
  children: ReactNode
}) {
  const [open, setOpen] = useState(false)
  // Whether it was open when the press began, so the click that follows can toggle it.
  const press = useRef<{ pointer: string; wasOpen: boolean } | null>(null)
  // When keyboard focus opened it. Focusing a trigger below the fold scrolls the page to it, and Radix closes a tooltip
  // on any scroll: a keyboard user on a phone saw every (?) close as it opened. A close just after that focus, while
  // the trigger still has it, is that scroll's, so it's ignored; leaving the trigger and Escape still close it.
  const focusOpened = useRef(0)
  const trigger = useRef<HTMLButtonElement | null>(null)
  const change = (next: boolean) => {
    const ownScroll = Date.now() - focusOpened.current < SCROLL_GRACE && document.activeElement === trigger.current
    if (!next && ownScroll) return
    setOpen(next)
  }
  if (content == null || content === '') return <>{children}</>
  return (
    <Provided>
      <RadixTooltip.Root open={open} onOpenChange={change}>
        <RadixTooltip.Trigger
          ref={trigger}
          type="button"
          className={className ?? 'hint-trigger'}
          aria-label={label}
          // preventDefault skips Radix's own handler: it would close the tooltip on every press.
          onPointerDown={(e) => {
            press.current = { pointer: e.pointerType, wasOpen: open }
            e.preventDefault()
          }}
          onFocus={(e) => {
            // Focus from a press is the click's to handle; focus from the keyboard opens at once (Radix).
            if (press.current) e.preventDefault()
            else focusOpened.current = Date.now()
          }}
          onClick={(e) => {
            e.preventDefault()
            // A tap, or Enter or Space, toggles it; a mouse click keeps it open (hovering already opened it).
            const p = press.current
            press.current = null
            setOpen(p && p.pointer !== 'touch' ? true : !(p ? p.wasOpen : open))
          }}
          onBlur={() => {
            press.current = null
            focusOpened.current = 0
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              focusOpened.current = 0
              setOpen(false)
            }
          }}
        >
          {children}
        </RadixTooltip.Trigger>
        <Tip content={content} side={side} />
      </RadixTooltip.Root>
    </Provided>
  )
}

/** A small (?) with a sentence or two, for the rare thing that needs explaining. */
export function Help({
  children,
  label = 'What is this?',
  side,
}: {
  children: ReactNode
  label?: string
  side?: 'top' | 'bottom'
}) {
  return (
    <span className="help">
      <Hint content={children} label={label} className="help-btn" side={side}>
        <QuestionIcon size={14} weight="bold" aria-hidden />
      </Hint>
    </span>
  )
}
