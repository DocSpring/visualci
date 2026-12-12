import { useEffect, useRef } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { errorMessage } from '../api/client'
import { useCheckGitlabProject } from '../api/gitlab'
import { Button } from './ui'

/**
 * A GitLab project waiting for VisualCI's bot (sc-11968): invite it on GitLab, then come back. It's checked again on
 * "Check again" and whenever this tab comes back into view, so someone who just invited the bot needn't click. Once
 * linked, it opens the project's settings, where its webhook is the next step.
 */
/** `lead`: why it waits again, when a sync found the bot gone (`link_lost`). `bot`: the bot's username to invite. */
export function GitlabWaiting({ org, project, url, bot = 'visualci', lead }: { org: string; project: string; url: string; bot?: string; lead?: string }) {
  const navigate = useNavigate()
  const check = useCheckGitlabProject(org, project)
  const path = url.replace(/^https?:\/\/[^/]+\//, '')
  const run = () =>
    check.mutate(undefined, {
      onSuccess: (r) => {
        if (r.state === 'linked') navigate({ to: '/$org/$project', params: { org, project: r.project }, search: { tab: 'settings' } })
      },
    })
  const latest = useRef({ run, busy: check.isPending })
  useEffect(() => {
    latest.current = { run, busy: check.isPending }
  })
  // Only coming back counts: the tab must have lost focus or been hidden first (opening the page checks nothing)
  useEffect(() => {
    let away = false
    const left = () => {
      away = true
    }
    const back = () => {
      if (!away || document.visibilityState !== 'visible' || latest.current.busy) return
      away = false
      latest.current.run()
    }
    const changed = () => (document.visibilityState === 'visible' ? back() : left())
    window.addEventListener('blur', left)
    window.addEventListener('focus', back)
    document.addEventListener('visibilitychange', changed)
    return () => {
      window.removeEventListener('blur', left)
      window.removeEventListener('focus', back)
      document.removeEventListener('visibilitychange', changed)
    }
  }, [])
  return (
    <div className="panel gitlab-waiting">
      <h2>
        {`Invite @${bot} to `}
        {path}
      </h2>
      {lead ? (
        <p className="notice" data-tone="changed" role="status">
          {lead}
        </p>
      ) : (
        <p className="muted">
          {`VisualCI’s bot posts a status and a comment on each merge request. Add @${bot} to the project as a Developer, then come back here.`}
        </p>
      )}
      <div className="setup-row">
        <a className="btn btn-primary" href={`${url}/-/project_members`} target="_blank" rel="noreferrer">
          {`Invite @${bot} on GitLab`}
        </a>
        <Button loading={check.isPending} onClick={run}>
          Check again
        </Button>
        {/* After the buttons in their row, so a message never moves them */}
        <span className="gitlab-waiting-status" aria-live="polite">
          {check.error ? (
            <span className="field-error" role="alert">
              {errorMessage(check.error)}
            </span>
          ) : check.data?.state === 'waiting' ? (
            <span className="muted">{`@${bot} isn’t on the project yet.`}</span>
          ) : null}
        </span>
      </div>
    </div>
  )
}
