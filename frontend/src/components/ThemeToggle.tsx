import { MonitorIcon, MoonIcon, SunIcon } from '@phosphor-icons/react'
import { useTheme, type ThemePref } from '../lib/theme'
import { Tooltip } from './Tooltip'

const nextTheme: Record<ThemePref, ThemePref> = { system: 'light', light: 'dark', dark: 'system' }

/** Cycles the theme: system, light, dark. */
export function ThemeToggle() {
  const [pref, setPref] = useTheme()
  const next = nextTheme[pref]
  const Icon = pref === 'light' ? SunIcon : pref === 'dark' ? MoonIcon : MonitorIcon
  return (
    <Tooltip content={`Theme: ${pref}. Click to switch to ${next}.`} side="bottom">
      <button type="button" className="icon-btn" onClick={() => setPref(next)} aria-label={`Theme: ${pref}. Switch to ${next}`}>
        <Icon size={17} />
      </button>
    </Tooltip>
  )
}
