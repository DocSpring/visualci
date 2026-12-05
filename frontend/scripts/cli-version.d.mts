export const PLACEHOLDER: RegExp
export const SHA256_PLACEHOLDER: RegExp
export const LINUX_TARBALL: string
export function fillCliVersion(text: string, version: string, sha256: string): string
export function latestCliSha256(): Promise<string>
export function releaseSha256(version: string): Promise<{ sha?: string; reason?: string }>
export function latestCliVersion(): Promise<string>
