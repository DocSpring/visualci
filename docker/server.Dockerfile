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

FROM rust:1.99.1-trixie AS build
WORKDIR /src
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
