# syntax=docker/dockerfile:1

FROM node:22-alpine AS frontend
WORKDIR /src
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY frontend/ ./
RUN npm run build

FROM rust:1-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl tini \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 app
WORKDIR /app
COPY --from=builder /src/target/release/olx-hunter /app/olx-hunter
COPY --from=frontend /src/dist /app/frontend/dist
COPY config.example.toml /app/
RUN mkdir -p /app/data && chown -R app:app /app
USER app
EXPOSE 8765
HEALTHCHECK CMD curl -fsS http://127.0.0.1:8765/healthz || exit 1
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["./olx-hunter", "serve", "--bind", "0.0.0.0:8765"]
