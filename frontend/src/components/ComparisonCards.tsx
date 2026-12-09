import { COMPARISON_CHOICES } from '../lib/diffOptions'
import { Help } from './ui'

/** Default or Custom, as radio cards, each with what it does in its tooltip. Disabled with its fieldset. */
export function ComparisonCards({ name, custom, onChange }: { name: string; custom: boolean; onChange: (custom: boolean) => void }) {
  return (
    <div className="radio-cards" role="radiogroup" aria-label="Comparison">
      {(['default', 'custom'] as const).map((key) => {
        const c = COMPARISON_CHOICES[key]
        const checked = custom === (key === 'custom')
        return (
          <label key={key} className="radio-card" data-checked={checked || undefined}>
            <input type="radio" name={name} checked={checked} onChange={() => onChange(key === 'custom')} />
            <strong>
              {c.title} <Help label={`About ${c.title}`}>{c.body}</Help>
            </strong>
          </label>
        )
      })}
    </div>
  )
}
