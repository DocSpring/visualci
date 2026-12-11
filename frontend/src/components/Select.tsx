import { useId, type ComponentPropsWithRef, type ReactNode } from 'react'
import * as RadixSelect from '@radix-ui/react-select'
import { CaretDownIcon, CheckIcon } from '@phosphor-icons/react'
import './select.css'

export type SelectOption<V extends string> = {
  value: V
  label: ReactNode
  /** A line under the label in the list, saying what picking it means. The trigger shows only the label. */
  description?: ReactNode
}

type TriggerProps = Omit<ComponentPropsWithRef<'button'>, 'value' | 'defaultValue' | 'onChange' | 'children'>

/**
 * A dropdown for picking one of a few values, in place of the browser's <select> (which CI refuses in frontend/: it's
 * shorter than the inputs and buttons beside it and draws its own arrow). The trigger is as tall as an input (`sm`: as
 * tall as a small button), with the chevron inside it. The list opens below it (above when there's no room), on a
 * click, a tap, Enter, Space or an arrow key; arrows and typing a label's first letters move through it, Enter picks
 * and Escape closes. It's Radix Select: the trigger is a combobox and the list a listbox of options. Other props (an
 * id for a <label htmlFor>, aria-label, a tooltip's handlers) go on the trigger.
 */
export function Select<V extends string>({
  value,
  onValueChange,
  options,
  size = 'md',
  align = 'start',
  className,
  disabled,
  ...trigger
}: TriggerProps & {
  value: V
  onValueChange: (value: V) => void
  options: readonly SelectOption<V>[]
  size?: 'md' | 'sm'
  /** Which edge of the trigger the list lines up with: `end` for a trigger at the right of its row, so a list wider
   * than the trigger stays inside the column. */
  align?: 'start' | 'end'
}) {
  const id = useId()
  return (
    <RadixSelect.Root value={value} onValueChange={(v) => onValueChange(v as V)} disabled={disabled}>
      <RadixSelect.Trigger {...trigger} className={['select', size === 'sm' && 'select-sm', className].filter(Boolean).join(' ')}>
        <span className="select-value">
          <RadixSelect.Value />
        </span>
        <RadixSelect.Icon className="select-chevron">
          <CaretDownIcon size={size === 'sm' ? 12 : 14} weight="bold" aria-hidden />
        </RadixSelect.Icon>
      </RadixSelect.Trigger>
      <RadixSelect.Portal>
        <RadixSelect.Content className="select-list" position="popper" side="bottom" align={align} sideOffset={4} collisionPadding={8}>
          <RadixSelect.Viewport className="select-viewport">
            {options.map((o, i) => (
              // An option is named as it reads: its label, then its description when it has one (axe's
              // label-content-name-mismatch). Radix names it by its label alone.
              <RadixSelect.Item
                key={o.value}
                value={o.value}
                className={`select-option${o.description ? ' has-description' : ''}`}
                aria-labelledby={o.description ? `${id}-${i}-label ${id}-${i}-description` : `${id}-${i}-label`}
              >
                <span className="select-check">
                  <RadixSelect.ItemIndicator>
                    <CheckIcon size={14} weight="bold" aria-hidden />
                  </RadixSelect.ItemIndicator>
                </span>
                <span className="select-option-text">
                  <span id={`${id}-${i}-label`}>
                    <RadixSelect.ItemText>{o.label}</RadixSelect.ItemText>
                  </span>
                  {o.description && (
                    <span id={`${id}-${i}-description`} className="select-option-description">
                      {o.description}
                    </span>
                  )}
                </span>
              </RadixSelect.Item>
            ))}
          </RadixSelect.Viewport>
        </RadixSelect.Content>
      </RadixSelect.Portal>
    </RadixSelect.Root>
  )
}
