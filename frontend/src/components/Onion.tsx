import { useContext, useId } from 'react'
import { Help } from './ui'
import { NEW, OldSide, OnionOpacity } from './PageImages'

/** The onion skin's opacity control, in the review bar where the Highlight sits in the other views. */
export function OpacityPick() {
  const { opacity, setOpacity } = useContext(OnionOpacity)
  const old = useContext(OldSide)
  const id = useId()
  return (
    <span className="opacity-pick">
      <label htmlFor={id}>Opacity</label>
      <Help label="What does the opacity do?">
        How much of {NEW.toLowerCase()} shows over the {old.toLowerCase()}: 0% is the {old.toLowerCase()} alone, 100%{' '}
        {NEW.toLowerCase()} alone.
      </Help>
      <input
        id={id}
        type="range"
        className="opacity-range"
        min={0}
        max={100}
        step={5}
        value={opacity}
        aria-valuetext={`${opacity}%`}
        onChange={(e) => setOpacity(Number(e.target.value))}
      />
      <span className="opacity-value">{opacity}%</span>
    </span>
  )
}
