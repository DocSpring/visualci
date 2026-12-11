// Every package in the workspace carries one version, released together under one js-v* tag, and each depends on
// the others (@visualci-com/core, @visualci-com/playwright) through the workspace (pnpm pack turns that into the exact version).
import { readFileSync } from 'node:fs'

const packages = ['core', 'playwright', 'cypress', 'storybook']
const read = (p) => JSON.parse(readFileSync(new URL(`../${p}/package.json`, import.meta.url), 'utf8'))
const versions = new Set(packages.map((p) => read(p).version))
if (versions.size !== 1) {
  console.error(`the packages' versions differ: ${packages.map((p) => `${p} ${read(p).version}`).join(', ')}`)
  process.exit(1)
}
for (const p of packages.filter((p) => p !== 'core')) {
  const deps = Object.entries(read(p).dependencies ?? {}).filter(([name]) => name.startsWith('@visualci-com/'))
  if (!deps.some(([name]) => name === '@visualci-com/core')) deps.push(['@visualci-com/core', undefined])
  for (const [name, range] of deps) {
    if (range !== 'workspace:*') {
      console.error(`${p} depends on ${name} ${range}: use workspace:*`)
      process.exit(1)
    }
  }
}
console.log(`every package is ${[...versions][0]}`)
