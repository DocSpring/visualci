#!/usr/bin/env bash
# Installs rust-toolchain.toml's toolchain (and any targets given: `scripts/ci/rust.sh wasm32-unknown-unknown`). When the
# runner image holds a partial copy of that toolchain, rustup's own recovery can fail ("recovering from a partially
# installed toolchain ... detected conflict: 'bin/cargo-clippy'", 5 Dec 2026, run 47557914331 on ubuntu-26.04), so on
# a failure it removes the toolchain and installs it once more from scratch. A partial copy can also pass for whole:
# rustup "using existing install" adds clippy and rustfmt and succeeds, but cargo is missing ("error: 'cargo' is not
# installed for the toolchain", 6 Dec 2026, run 47600939278's clients job), so the install counts only once the tools
# each job runs answer.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
channel=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
install() {
  # With no argument, rustup reads rust-toolchain.toml: its channel and its components (rustfmt, clippy, llvm-tools).
  rustup toolchain install || return 1
  if [ $# -gt 0 ]; then rustup target add "$@" || return 1; fi
  rustc --version && cargo --version && cargo clippy --version && cargo fmt --version
}
if ! install "$@"; then
  echo "::warning::rustup couldn't install $channel over the runner's copy, or left a tool missing; removing it and installing again"
  rustup toolchain uninstall "$channel" || rm -rf "${RUSTUP_HOME:-$HOME/.rustup}/toolchains/$channel-"*
  install "$@"
fi
rustup show active-toolchain
