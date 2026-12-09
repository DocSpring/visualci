import { type DiffOptions, SCREENSHOT_DEFAULT } from '../lib/diffOptions'
import { ComparisonCards } from './ComparisonCards'
import { Field } from './ui'

/** A project's comparison: the default for each snapshot's kind, or its own threshold and anti-aliasing setting. */
export function DiffOptionsFields({
  id,
  value,
  onChange,
}: {
  id: string
  value: DiffOptions
  onChange: (v: DiffOptions) => void
}) {
  const custom = value.threshold !== null
  return (
    <>
      <ComparisonCards
        name={`${id}-comparison`}
        custom={custom}
        onChange={(c) => onChange(c ? SCREENSHOT_DEFAULT : { threshold: null, ignore_anti_aliasing: null })}
      />
      {custom && (
        <>
          <Field label="Threshold" htmlFor={`${id}-threshold`} hint="0 compares exactly; above 0 is a colour threshold.">
            <input
              id={`${id}-threshold`}
              className="input mono input-short"
              type="number"
              min={0}
              max={1}
              step="any"
              required
              value={value.threshold ?? 0}
              onChange={(e) => onChange({ ...value, threshold: Number(e.target.value) })}
            />
          </Field>
          <label className="check">
            <input
              type="checkbox"
              checked={value.ignore_anti_aliasing ?? false}
              onChange={(e) => onChange({ ...value, ignore_anti_aliasing: e.target.checked })}
            />
            <span>
              <strong>Ignore anti-aliased pixels</strong>
            </span>
          </label>
        </>
      )}
    </>
  )
}
