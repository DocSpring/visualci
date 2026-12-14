import { useMutation, useQueryClient } from '@tanstack/react-query'
import { post } from './client'
import { keys } from './hooks'

/** Mail to the person's address that bounced or was paused (Postmark's bounce webhook). `bounced` and `complained`
 * stop everything but security emails; `paused` holds optional emails until `until`. */
export type MailHold = {
  address: string
  state: 'bounced' | 'complained' | 'paused'
  /** What the receiving server said, as Postmark recorded it. */
  reason: string | null
  since?: string | null
  until?: string | null
}

/** "Send again": email the address again. Postmark may refuse (a spam complaint), with its reason. */
export function useSendMailAgain() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => post<{ ok: true }>('/api/ui/me/mail-hold/send-again', {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.me }),
  })
}
