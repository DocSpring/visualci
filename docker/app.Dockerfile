# VisualCI on Laravel Rust (app/, sc-8900): one image for every process. `serve` is the web server (port 5150),
# `queue:work` a worker, `schedule:work` the scheduler, `migrate --force` the migrations (the deploy's hook). The
# React frontend's build is the image's public/, next to the binary's base path, so the web server serves it and its
# Content-Security-Policy hashes the very page it serves (app/src/http/security.rs refuses to boot without it).

FROM node:24-trixie-slim@sha256:dba4ec110a0d6a2f5c030319586a231e634325e344b80577e25f9cbf303aa6f7 AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json* frontend/pnpm-lock.yaml* ./
RUN corepack enable && (if [ -f pnpm-lock.yaml ]; then pnpm install --frozen-lockfile; else npm ci; fi)
COPY frontend/ ./
# 1 in CI's production image: the app's Plausible snippet (frontend/analytics.ts).
ARG VISUALCI_ANALYTICS=0
ENV VISUALCI_ANALYTICS=${VISUALCI_ANALYTICS}
# The site's Compare two PDFs page (and its WebAssembly) is served by the site's Worker, never by the app.
ENV VISUALCI_SKIP_WASM=1
# The CLI release the add-to-CI snippets install (frontend/scripts/cli-version.mjs); CI passes the newest release.
ARG VISUALCI_CLI_VERSION=
ENV VISUALCI_CLI_VERSION=${VISUALCI_CLI_VERSION}
# And its checksum, which the snippets check the download against
ARG VISUALCI_CLI_SHA256=
ENV VISUALCI_CLI_SHA256=${VISUALCI_CLI_SHA256}
RUN if [ -f pnpm-lock.yaml ]; then pnpm build; else npm run build; fi

# cargo-chef: the dependencies build in a layer of their own, rebuilt only when a Cargo.toml or Cargo.lock changes.
FROM rust:1.100.1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS chef
RUN cargo install cargo-chef --locked
WORKDIR /src

# The root workspace: the app and the CLI's crates it uses by path (visualci-core, snapshot-diff)
FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY app/ app/
RUN cargo chef prepare --recipe-path /recipe.json

FROM chef AS build
COPY --from=planner /recipe.json /recipe.json
RUN cargo chef cook --release --locked -p visualci-app --recipe-path /recipe.json
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY app/ app/
# app/src/skills.rs embeds the skills
COPY plugin/skills/ plugin/skills/
ARG BUILD_SHA=dev
ENV BUILD_SHA=${BUILD_SHA}
RUN cargo build --release --locked -p visualci-app --bin visualci-app

# The binary the runtime image takes. CI builds it with its compile cache, in this same rust image, and passes it in as
# the named build context `bin` (docker build --build-context bin=<dir>), which replaces this stage: the Rust stages
# above then don't run. A plain docker build compiles it here.
FROM scratch AS bin
COPY --from=build /src/target/release/visualci-app /visualci-app

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
# Debian's security updates on top of the pinned base image (CI scans the result with Trivy). CI passes today's date,
# so BuildKit's layer cache never keeps yesterday's packages.
ARG SECURITY_UPDATES_DATE=
RUN apt-get update && apt-get upgrade -y --no-install-recommends \
 && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --create-home visualci
WORKDIR /app
COPY --from=bin /visualci-app /usr/local/bin/visualci-app
COPY --from=frontend /src/frontend/dist ./public
# Views that replace a package's (the OAuth consent page: resources/views/vendor/oauth)
COPY app/resources ./resources
# Laravel's storage directory (framework files). The pods' root filesystem is read-only, so the deployment mounts an
# emptyDir here; caches, sessions and the queue are in Postgres (CACHE_STORE, SESSION_DRIVER, QUEUE_CONNECTION).
RUN mkdir -p storage/app storage/framework storage/logs && chown -R visualci:visualci storage
ARG RENDERER_VERSION
RUN test -n "$RENDERER_VERSION"
USER visualci
ENV APP_ENV=production APP_BASE_PATH=/app SERVER_HOST=0.0.0.0 SERVER_PORT=5150 LOG_CHANNEL=stderr \
    VISUALCI_RENDERER_VERSION=${RENDERER_VERSION}
EXPOSE 5150 5151
ENTRYPOINT ["/usr/local/bin/visualci-app"]
CMD ["serve"]
