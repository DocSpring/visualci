import { useState } from 'react'
import { errorMessage } from '../api/client'
import { slugify } from '../lib/format'
import { Button, Field } from './ui'

/** Name + slug form for organizations and projects. The slug follows the name until edited. */
export function CreateForm({
  idPrefix,
  submitLabel,
  namePlaceholder,
  slugPrefix,
  pending,
  error,
  onSubmit,
  onCancel,
}: {
  idPrefix: string
  submitLabel: string
  namePlaceholder: string
  slugPrefix: string
  pending: boolean
  error: unknown
  onSubmit: (v: { name: string; slug: string }) => void
  onCancel?: () => void
}) {
  const [name, setName] = useState('')
  const [slug, setSlug] = useState('')
  const [slugEdited, setSlugEdited] = useState(false)
  const effectiveSlug = slugEdited ? slug : slugify(name)
  const slugValid = /^[a-z0-9-]{1,60}$/.test(effectiveSlug)

  return (
    <form
      className="create-form"
      onSubmit={(e) => {
        e.preventDefault()
        if (slugValid) onSubmit({ name: name.trim(), slug: effectiveSlug })
      }}
    >
      <Field label="Name" htmlFor={`${idPrefix}-name`}>
        <input
          id={`${idPrefix}-name`}
          className="input"
          required
          autoFocus
          placeholder={namePlaceholder}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </Field>
      <Field
        label="Slug"
        htmlFor={`${idPrefix}-slug`}
        hint={
          <>
            Used in URLs: <span className="mono">{slugPrefix}{effectiveSlug || '…'}</span>
          </>
        }
        error={effectiveSlug && !slugValid ? 'Use lowercase letters, digits and dashes.' : null}
      >
        <input
          id={`${idPrefix}-slug`}
          className="input mono"
          required
          value={effectiveSlug}
          onChange={(e) => {
            setSlugEdited(true)
            setSlug(e.target.value)
          }}
        />
      </Field>
      {error != null && <div className="field-error" role="alert">{errorMessage(error)}</div>}
      <div className="form-actions">
        <Button type="submit" variant="primary" loading={pending} disabled={!slugValid || !name.trim()}>
          {submitLabel}
        </Button>
        {onCancel && (
          <Button variant="ghost" onClick={onCancel}>
            Cancel
          </Button>
        )}
      </div>
    </form>
  )
}
