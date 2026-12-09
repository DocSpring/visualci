import { describe, expect, it } from 'vitest'
import { render } from '@testing-library/react'
import { BuildSkeleton, OrgSkeleton, ProjectSkeleton, skeletonFor } from '../components/PageSkeletons'

describe("each page's loading state", () => {
  it('is the page the address shows', () => {
    expect(skeletonFor('/acme')?.type).toBe(OrgSkeleton)
    expect(skeletonFor('/acme/web')?.type).toBe(ProjectSkeleton)
    expect(skeletonFor('/acme/web/builds/7')?.type).toBe(BuildSkeleton)
    expect(skeletonFor('/acme/web/builds/7')?.props).toEqual({ number: 7 })
  })

  it("leaves other pages the plain skeleton: the app's own, an organization's settings, a snapshot", () => {
    for (const path of ['/', '/account', '/staff/feedback', '/acme/settings', '/acme/billing', '/acme/repositories', '/acme/web/builds/7/snapshots/x', '/acme/web/builds/007']) {
      expect(skeletonFor(path)).toBeNull()
    }
  })

  it("keeps the page's fixed words and draws blocks only where its data goes", () => {
    const { container } = render(<BuildSkeleton number={7} />)
    expect(container.querySelector('h1')?.textContent).toBe('Build #7')
    expect(container.querySelector('[aria-busy="true"]')).not.toBeNull()
    const project = render(<ProjectSkeleton />).container
    expect([...project.querySelectorAll('th')].map((th) => th.textContent)).toEqual(['Build', 'Branch', 'Result', 'Snapshots', 'When'])
    expect(project.querySelectorAll('tbody tr')).toHaveLength(6)
  })
})
