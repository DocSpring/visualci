// A Playwright reporter that empties the run's snapshot folder when the run starts and uploads what the tests queued
// when it ends, with the `visualci` CLI. Add it beside your usual reporter:
//
//   reporter: [['list'], ['@visualci-com/playwright/reporter']]
//
// A sharded run (`--shard 2/4`) finalizes its own shard, so create the build once with
// `visualci build create --shards 4` and export VISUALCI_BUILD_ID to every shard.

import { reset, upload } from '@visualci-com/core'
import type { FullConfig, Reporter } from '@playwright/test/reporter'

export default class VisualCIReporter implements Reporter {
  private shard?: number

  onBegin(config: FullConfig): void {
    reset()
    // The build's shards count from 0, Playwright's from 1. Only CI's build has shards: a local run makes its own.
    if (config.shard && process.env.VISUALCI_BUILD_ID) this.shard = config.shard.current - 1
  }

  onEnd(): void {
    upload({ shard: this.shard })
  }

  printsToStdio(): boolean {
    return false
  }
}
