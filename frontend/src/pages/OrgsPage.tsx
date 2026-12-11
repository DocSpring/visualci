import { useState } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { CaretRightIcon, GithubLogoIcon, PlusIcon } from '@phosphor-icons/react'
import { useCreateOrg, useMe } from '../api/hooks'
import { CreateForm } from '../components/CreateForm'
import { HeardAboutCard } from '../components/HeardAboutCard'
import { roleLabel } from '../components/roles'
import { Button } from '../components/ui'

export function OrgsPage() {
  const me = useMe().data!
  const create = useCreateOrg()
  const navigate = useNavigate()
  const orgs = me.organizations
  const [creating, setCreating] = useState(false)
  const showForm = creating || orgs.length === 0

  return (
    <div className="page page-narrow">
      <div className="page-head">
        <div>
          <h1>Organizations</h1>
          <p className="muted">Signed in as {me.user.login ? `@${me.user.login}` : me.user.email}</p>
        </div>
        {!showForm && (
          <div className="page-actions">
            <Button variant="ghost" onClick={() => setCreating(true)}>
              <PlusIcon size={15} weight="bold" /> New organization
            </Button>
            {/* The usual way in: install the GitHub App on an organization, which sets one up named after it */}
            <a className="btn btn-primary" href="/github/install/another">
              <GithubLogoIcon size={15} weight="bold" aria-hidden /> Add a GitHub organization
            </a>
          </div>
        )}
      </div>

      {me.heard_about_pending && me.heard_about_options && <HeardAboutCard options={me.heard_about_options} />}

      {orgs.length > 0 && (
        <ul className="rows">
          {orgs.map((o) => (
            <li key={o.slug}>
              <Link to="/$org" params={{ org: o.slug }} className="row-link org-row">
                <span className="org-initial" aria-hidden>
                  {o.name.slice(0, 1).toUpperCase()}
                </span>
                <span className="org-row-main">
                  <strong>{o.name}</strong>
                  <span className="mono muted">{o.slug}</span>
                </span>
                <span className="muted">{roleLabel(o.role)}</span>
                <span className="muted">{o.open_source_only ? 'Open source' : o.plan.name}</span>
                <CaretRightIcon size={16} className="row-caret" aria-hidden />
              </Link>
            </li>
          ))}
        </ul>
      )}

      {showForm && (
        <section className="panel">
          <h2>{orgs.length === 0 ? 'Create your first organization' : 'New organization'}</h2>
          <CreateForm
            idPrefix="org"
            submitLabel="Create organization"
            namePlaceholder="Northwind Labs"
            slugPrefix="app.visualci.com/"
            pending={create.isPending}
            error={create.error}
            onCancel={orgs.length > 0 ? () => setCreating(false) : undefined}
            onSubmit={(v) =>
              create.mutate(v, { onSuccess: ({ slug }) => navigate({ to: '/$org', params: { org: slug } }) })
            }
          />
        </section>
      )}
    </div>
  )
}
