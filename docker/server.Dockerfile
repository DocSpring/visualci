# VisualCI's web app and workers (one image; `start` runs the web server, `start --worker` a worker).

FROM node:24-trixie-slim AS frontend
WORKDIR /src/server/frontend
COPY server/frontend/package.json server/frontend/package-lock.json* server/frontend/pnpm-lock.yaml* ./
RUN corepack enable && (if [ -f pnpm-lock.yaml ]; then pnpm install --frozen-lockfile; else npm ci; fi)
COPY server/frontend/ ./
# 1 in CI's production image: the app's Plausible snippet (server/frontend/analytics.ts).
ARG VISUALCI_ANALYTICS=0
ENV VISUALCI_ANALYTICS=${VISUALCI_ANALYTICS}
RUN if [ -f pnpm-lock.yaml ]; then pnpm build; else npm run build; fi

# Dependencies build in a layer of their own (cargo-chef), rebuilt only when Cargo.toml or Cargo.lock change: a commit
# that only changes our code compiles only our crates.
FROM rust:1.99.1-trixie AS chef
RUN cargo install cargo-chef --locked --version 0.1.78
WORKDIR /src

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS build
COPY --from=planner /src/recipe.json recipe.json
COPY rust-toolchain.toml ./
RUN cargo chef cook --release --locked -p visualci_server --recipe-path recipe.json
COPY . .
ARG BUILD_SHA=dev
ENV BUILD_SHA=${BUILD_SHA}
RUN cargo build --release --locked -p visualci_server

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --create-home visualci
WORKDIR /app
COPY --from=build /src/target/release/visualci-server /usr/local/bin/visualci-server
COPY server/config ./config
COPY --from=frontend /src/server/frontend/dist ./frontend/dist
ARG RENDERER_VERSION
RUN test -n "$RENDERER_VERSION"
USER visualci
ENV LOCO_ENV=production RENDERER_VERSION=${RENDERER_VERSION}
EXPOSE 5150
ENTRYPOINT ["/usr/local/bin/visualci-server"]
CMD ["start"]
