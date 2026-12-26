import { useId, useState } from 'react'
import { useSendRequest } from '../api/hooks'
import { errorMessage } from '../api/client'
import { Button } from './ui'

/** "What do you need from VisualCI?": a plain text box the team reads and answers by email. */
export function RequestBox({ title = 'What do you need from VisualCI?', autoFocus = false }: { title?: string; autoFocus?: boolean }) {
  const id = useId()
  const send = useSendRequest()
  const [text, setText] = useState('')
  if (send.isSuccess) {
    return (
      <div className="request-box" role="status">
        <h3>Thanks.</h3>
        <p className="muted">We’ll reply to {send.data.email}.</p>
      </div>
    )
  }
  return (
    <form
      className="request-box"
      onSubmit={(e) => {
        e.preventDefault()
        if (text.trim()) send.mutate(text)
      }}
    >
      <h3>
        <label htmlFor={id}>{title}</label>
      </h3>
      <p className="muted">Your CI, your test tools, anything missing. We’ll work with you and build it.</p>
      <textarea id={id} className="input" rows={3} autoFocus={autoFocus} value={text} onChange={(e) => setText(e.target.value)} />
      {send.isError && <p className="field-error">{errorMessage(send.error)}</p>}
      <div className="request-actions">
        <Button type="submit" variant="primary" size="sm" loading={send.isPending} disabled={!text.trim()}>
          Send
        </Button>
      </div>
    </form>
  )
}

/** "Tell us what you need": a small link below the setup steps, which opens the request box in its place. */
export function RequestLink() {
  const [open, setOpen] = useState(false)
  if (open) return <RequestBox autoFocus />
  return (
    <p className="muted">
      <button type="button" className="link-btn" onClick={() => setOpen(true)}>
        Tell us what you need
      </button>
    </p>
  )
}
