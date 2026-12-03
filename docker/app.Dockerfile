# VisualCI on Laravel Rust (app/, sc-8900): one image for every process. `serve` is the web server (port 5150),
# `queue:work` a worker, `schedule:work` the scheduler, `migrate --force` the migrations (the deploy's hook). The
# React frontend's build is the image's public/, next to the binary's base path, so the web server serves it and its
# Content-Security-Policy hashes the very page it serves (app/src/http/security.rs refuses to boot without it).

FROM node:24-trixie-slim AS frontend
WORKDIR /src/server/frontend
COPY server/frontend/package.json server/frontend/package-lock.json* server/frontend/pnpm-lock.yaml* ./
RUN corepack enable && (if [ -f pnpm-lock.yaml ]; then pnpm install --frozen-lockfile; else npm ci; fi)
COPY server/frontend/ ./
# 1 in CI's production image: the app's Plausible snippet (server/frontend/analytics.ts).
ARG VISUALCI_ANALYTICS=0
ENV VISUALCI_ANALYTICS=${VISUALCI_ANALYTICS}
RUN if [ -f pnpm-lock.yaml ]; then pnpm build; else npm run build; fi

# cargo-chef: the dependencies build in a layer of their own, rebuilt only when app/Cargo.toml or Cargo.lock change.
FROM rust:1.99.1-trixie AS chef
RUN cargo install cargo-chef --locked
WORKDIR /src

# The CLI's crates the app uses by path (visualci-core, snapshot-diff) inherit fields from the repository's workspace:
# its manifest comes too, with only crates/* as members (the image doesn't need server/)
FROM chef AS workspace
COPY Cargo.toml ./
RUN sed -i 's|^members = .*|members = ["crates/*"]|' Cargo.toml
COPY crates/ crates/

FROM workspace AS planner
COPY app/ app/
RUN cd app && cargo chef prepare --recipe-path /recipe.json

FROM workspace AS build
COPY --from=planner /recipe.json /recipe.json
RUN mkdir app && cd app && cargo chef cook --release --locked --recipe-path /recipe.json
COPY app/ app/
# app/src/skills.rs embeds the skills
COPY skills/ skills/
ARG BUILD_SHA=dev
ENV BUILD_SHA=${BUILD_SHA}
RUN cd app && cargo build --release --locked --bin visualci-app

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --create-home visualci
WORKDIR /app
COPY --from=build /src/app/target/release/visualci-app /usr/local/bin/visualci-app
COPY --from=frontend /src/server/frontend/dist ./public
# Laravel's storage directory (framework files). The pods' root filesystem is read-only, so the deployment mounts an
# emptyDir here; caches, sessions and the queue are in Postgres (CACHE_STORE, SESSION_DRIVER, QUEUE_CONNECTION).
RUN mkdir -p storage/app storage/framework storage/logs && chown -R visualci:visualci storage
ARG RENDERER_VERSION
RUN test -n "$RENDERER_VERSION"
USER visualci
ENV APP_ENV=production APP_BASE_PATH=/app SERVER_HOST=0.0.0.0 SERVER_PORT=5150 LOG_CHANNEL=stderr \
    RENDERER_VERSION=${RENDERER_VERSION}
EXPOSE 5150
ENTRYPOINT ["/usr/local/bin/visualci-app"]
CMD ["serve"]
