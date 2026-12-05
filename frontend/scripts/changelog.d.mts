// Types for src/__tests__/changelog.test.ts.
export type ChangelogDay = { day: string; body: string; date: string; updated: string }
export type Changelog = { title: string; description: string; intro: string; days: ChangelogDay[]; updated: string }
type Render = (markdown: string) => string | Promise<string>
export const changelogFile: string
export function nzOffset(day: string): string
export function parseChangelog(source: string): Changelog
export function loadChangelog(): Promise<Changelog>
export function withUpdated(log: Changelog, committed: string): Changelog
export function changelogHtml(log: Changelog, render: Render): Promise<string>
export function changelogMarkdown(log: Changelog): string
export function changelogFeed(log: Changelog, render: Render): Promise<string>
