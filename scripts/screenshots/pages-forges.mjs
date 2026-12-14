// The screenshots of GitLab and Codeberg (sc-11968, sc-8518): adding their projects, their settings and webhooks, and
// links a sync lost (sc-11971). pages.mjs lists them with the rest.

// The screenshots' GitLab newcomer, signed in only with GitLab (demo/gitlab.rs)
const GITLAB_EMAIL = 'mary@example.com'
/** Joan, signed in only with Codeberg, admin of Nebula (demo/codeberg.rs). */
const CODEBERG_EMAIL = 'joan@example.com'
// Relay's admin: a link a sync lost on each forge (sc-11971)
const LINK_LOST_EMAIL = 'annie@example.com'

/** The forge shots, in pages.mjs's form (`ALL` its variants, `NOW` the shots' clock). */
export function forgeShots({ ALL, NOW }) {
  return [
    // GitLab (sc-11968): Mary, signed in only with GitLab, gets the GitLab page; a URL it can't take says why (the request
    // answered in the browser); a project waiting for VisualCI's bot, here and on its own page; a linked one's webhook
    ['app/repositories/gitlab', '/orbit/repositories', GITLAB_EMAIL, ALL],
    ['app/repositories/gitlab-error', '/orbit/repositories', GITLAB_EMAIL, ALL, {
      fill: { 'GitLab project URL': 'https://github.com/orbit/rover' },
      clicks: ['Add project'],
      answer: { '/api/ui/orgs/orbit/gitlab-projects': [400, { error: 'bad_request', description: 'Not a GitLab project URL' }] },
    }],
    // A project URL on a GitLab the organization hasn't added: offered to add it, in place of an error (decided in the
    // browser: nothing is sent)
    ['app/repositories/gitlab-other', '/orbit/repositories', GITLAB_EMAIL, ALL, {
      fill: { 'GitLab project URL': 'https://gitlab.orbit.test/orbit/rover' },
      clicks: ['Add project'],
    }],
    // The same for someone who isn't an admin: they ask one. A GitLab the organization has added: its project needs an
    // access token. Someone also signed in with GitHub can switch to it
    ['app/repositories/gitlab-other/member', '/orbit/repositories', GITLAB_EMAIL, ALL, {
      patch: { '/api/ui/orgs/orbit': (d) => ({ ...d, role: 'member' }) },
      fill: { 'GitLab project URL': 'https://gitlab.orbit.test/orbit/rover' },
      clicks: ['Add project'],
    }],
    ['app/repositories/gitlab-own', '/orbit/repositories', GITLAB_EMAIL, ALL, {
      patch: { '/api/ui/orgs/orbit': (d) => ({ ...d, gitlab_instances: [{ id: '1', forge: 'gitlab', base_url: 'https://gitlab.orbit.test', client_id: 'visualci', sign_in_url: '/auth/gitlab/1', callback_url: 'https://app.visualci.com/auth/gitlab/1/callback', created_at: NOW }] }) },
      fill: { 'GitLab project URL': 'https://gitlab.orbit.test/orbit/rover' },
    }],
    ['app/repositories/gitlab-own/hint', '/orbit/repositories', GITLAB_EMAIL, ALL, {
      patch: { '/api/ui/orgs/orbit': (d) => ({ ...d, gitlab_instances: [{ id: '1', forge: 'gitlab', base_url: 'https://gitlab.orbit.test', client_id: 'visualci', sign_in_url: '/auth/gitlab/1', callback_url: 'https://app.visualci.com/auth/gitlab/1/callback', created_at: NOW }] }) },
      fill: { 'GitLab project URL': 'https://gitlab.orbit.test/orbit/rover' },
      hint: 'About access token',
    }],
    ['app/repositories/gitlab-from-github', '/acme/repositories?source=gitlab', true, ALL],
    ['app/repositories/gitlab-waiting', '/orbit/repositories?source=gitlab&waiting=rover', GITLAB_EMAIL, ALL],
    ['app/project/gitlab-waiting', '/orbit/rover', GITLAB_EMAIL, ALL],
    // Checked again before the bot was added (unshot.mjs, sc-12911)
    ['app/project/gitlab-waiting/checked', '/orbit/rover', GITLAB_EMAIL, ALL, { answer: { 'POST /api/ui/orgs/orbit/projects/rover/gitlab-check': [200, { state: 'waiting', project: 'rover', url: 'https://gitlab.com/orbit/rover' }] }, clicks: ['Check again'] }],
    ['app/project/settings/gitlab-webhook', '/orbit/lander?tab=settings', GITLAB_EMAIL, ALL],
    // Its webhook working; seen by a member, who doesn't get the secret; and on the organization's own GitLab, where the
    // access token adds it
    ['app/project/settings/gitlab-webhook/working', '/orbit/lander?tab=settings', GITLAB_EMAIL, ALL, { patch: { '/api/ui/orgs/orbit/projects/lander': (d) => ({ ...d, project: { ...d.project, forge_webhook_at: '2026-11-20T13:00:00Z' } }) } }],
    ['app/project/settings/gitlab-webhook/member', '/orbit/lander?tab=settings', GITLAB_EMAIL, ALL, { patch: { '/api/ui/orgs/orbit/projects/lander': (d) => ({ ...d, role: 'member', gitlab_webhook: { ...d.gitlab_webhook, secret: null } }) } }],
    ['app/project/settings/gitlab-webhook/own-gitlab', '/orbit/lander?tab=settings', GITLAB_EMAIL, ALL, { patch: { '/api/ui/orgs/orbit/projects/lander': (d) => ({ ...d, project: { ...d.project, repository_url: 'https://gitlab.orbit.test/orbit/lander' } }) } }],
    // A link a sync lost (sc-11971): the project's page says why with the fix, and its settings offer to link it again
    // (GitLab's waits for the bot, with Check again)
    ['app/project/link-lost/github', '/relay/beacon', LINK_LOST_EMAIL, ALL],
    ['app/project/settings/link-lost/github', '/relay/beacon?tab=settings', LINK_LOST_EMAIL, ALL],
    ['app/project/link-lost/gitlab', '/relay/probe', LINK_LOST_EMAIL, ALL],
    ['app/project/settings/link-lost/gitlab', '/relay/probe?tab=settings', LINK_LOST_EMAIL, ALL],
    ['app/project/link-lost/codeberg', '/relay/signal', LINK_LOST_EMAIL, ALL],
    ['app/project/settings/link-lost/codeberg', '/relay/signal?tab=settings', LINK_LOST_EMAIL, ALL],
    // Codeberg (sc-8518): Joan, signed in only with Codeberg, gets the Codeberg page; a repository VisualCI's bot can't
    // write to yet says what to do (answered in the browser); a linked repository's CI setup and its webhook, waiting
    // for its admin, then back from the one-click setup
    ['app/repositories/codeberg', '/nebula/repositories', CODEBERG_EMAIL, ALL],
    ['app/repositories/codeberg-error', '/nebula/repositories', CODEBERG_EMAIL, ALL, {
      fill: { 'Repository URL': 'https://codeberg.org/nebula/rocket' },
      clicks: ['Add repository'],
      answer: {
        '/api/ui/orgs/nebula/forgejo-projects': [400, {
          error: 'bad_request',
          description: "VisualCI can't reach nebula/rocket yet. Add visualci as a collaborator with Write access, then try again.",
        }],
      },
    }],
    // A repository on a Forgejo the organization added before: its user's token. Someone also signed in with GitHub
    // can switch to it
    ['app/repositories/codeberg-own', '/nebula/repositories', CODEBERG_EMAIL, ALL, {
      patch: { '/api/ui/orgs/nebula': (d) => ({ ...d, gitlab_instances: [{ id: '2', forge: 'forgejo', base_url: 'https://git.nebula.test', client_id: 'visualci', sign_in_url: '/auth/forgejo/2', callback_url: 'https://app.visualci.com/auth/forgejo/2/callback', created_at: NOW }] }) },
      fill: { 'Repository URL': 'https://git.nebula.test/nebula/rocket' },
    }],
    ['app/repositories/codeberg-own/hint', '/nebula/repositories', CODEBERG_EMAIL, ALL, {
      patch: { '/api/ui/orgs/nebula': (d) => ({ ...d, gitlab_instances: [{ id: '2', forge: 'forgejo', base_url: 'https://git.nebula.test', client_id: 'visualci', sign_in_url: '/auth/forgejo/2', callback_url: 'https://app.visualci.com/auth/forgejo/2/callback', created_at: NOW }] }) },
      fill: { 'Repository URL': 'https://git.nebula.test/nebula/rocket' },
      hint: 'About access token',
    }],
    ['app/repositories/codeberg-from-github', '/acme/repositories?source=forgejo', true, ALL],
    ['app/project/codeberg-setup', '/nebula/comet', CODEBERG_EMAIL, ALL],
    ['app/project/settings/codeberg-webhook', '/nebula/comet?tab=settings', CODEBERG_EMAIL, ALL],
    ['app/project/settings/codeberg-webhook-added', '/nebula/comet?tab=settings&hook=added', CODEBERG_EMAIL, ALL],
    ['app/project/settings/codeberg-webhook-not-admin', '/nebula/comet?tab=settings&hook=not-admin', CODEBERG_EMAIL, ALL],
  ]
}
