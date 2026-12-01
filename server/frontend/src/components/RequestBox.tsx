import { useId, useState } from 'react'
import { useSendRequest } from '../api/hooks'
import { errorMessage } from '../api/client'
import { Button } from './ui'

/** "What do you need from VisualCI?": a plain text box the team reads and answers by email. */
export function RequestBox({ title = 'What do you need from VisualCI?' }: { title?: string }) {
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
      <textarea id={id} className="input" rows={3} value={text} onChange={(e) => setText(e.target.value)} />
      {send.isError && <p className="field-error">{errorMessage(send.error)}</p>}
      <div className="request-actions">
        <Button type="submit" variant="primary" size="sm" loading={send.isPending} disabled={!text.trim()}>
          Send
        </Button>
      </div>
    </form>
  )
}
