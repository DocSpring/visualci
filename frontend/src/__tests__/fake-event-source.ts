import { act } from '@testing-library/react'

// A stand-in for the browser's EventSource that the test drives.
export class FakeSource {
  static CONNECTING = 0
  static OPEN = 1
  static CLOSED = 2
  static all: FakeSource[] = []
  readyState = FakeSource.CONNECTING
  closed = false
  listeners: Record<string, (() => void)[]> = {}
  constructor(readonly url: string) {
    FakeSource.all.push(this)
  }
  static get last(): FakeSource | undefined {
    return FakeSource.all[FakeSource.all.length - 1]
  }
  addEventListener(name: string, fn: () => void) {
    ;(this.listeners[name] ??= []).push(fn)
  }
  close() {
    this.closed = true
    this.readyState = FakeSource.CLOSED
  }
  fire(name: string, state?: number) {
    if (state !== undefined) this.readyState = state
    act(() => this.listeners[name]?.forEach((fn) => fn()))
  }
}
