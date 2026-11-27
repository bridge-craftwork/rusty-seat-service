# syntax=docker/dockerfile:1.7

# ---- builder ----
FROM rust:1-bookworm AS builder
WORKDIR /app

# rbb-engine (rusty-bidding-bot) is a git dependency pinned by Cargo.lock; cargo fetches it from
# GitHub during the build. No sibling checkouts or build-contexts required — the
# image always builds pushed, pinned revisions.

# Cache deps separately from source. build.rs comes with the manifest: it
# reads Cargo.lock for the engine and card versions `/version` reports.
COPY Cargo.toml Cargo.lock build.rs ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && \
    cargo build --release && \
    rm -rf src target/release/deps/rusty_seat_service*

# The service's own commit, for /version (build.rs reads them; no .git in
# the build context). Declared after the dep layer so a new commit doesn't
# rebuild the dependencies. CI passes them; a local build without them
# reports "unknown".
ARG GIT_SHA=""
ARG GIT_DESCRIBE=""

# Real service source last so service-only edits leave dep layers cached.
COPY src/ ./src/
COPY wwwroot/ ./wwwroot/
RUN GIT_SHA="${GIT_SHA}" GIT_DESCRIBE="${GIT_DESCRIBE}" cargo build --release

# ---- runtime ----
FROM debian:bookworm-slim

# Base runtime packages — ca-certificates is required for outbound TLS,
# wget is required by HEALTHCHECK. Don't remove either.
ARG RUNTIME_PACKAGES=""
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates wget ${RUNTIME_PACKAGES} \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -r -u 1000 -m service \
    && mkdir -p /data && chown service:service /data

USER service
WORKDIR /app

COPY --from=builder /app/target/release/rusty-seat-service /app/rusty-seat-service
COPY --from=builder /app/wwwroot /app/wwwroot

# What the image is: OCI labels (`docker inspect`), and the tag it was built
# as for /version (compose sets IMAGE_TAG to the tag it pulls, overriding).
ARG GIT_SHA=""
ARG GIT_DESCRIBE=""
ARG IMAGE_TAG="unknown"
LABEL org.opencontainers.image.source="https://github.com/bridge-craftwork/rusty-seat-service" \
      org.opencontainers.image.revision="${GIT_SHA}" \
      org.opencontainers.image.version="${GIT_DESCRIBE}"
ENV IMAGE_TAG=${IMAGE_TAG}

ENV PORT=8006
ENV DATABASE_PATH=/data/rusty-seat-service.db
EXPOSE 8006

HEALTHCHECK --interval=30s --timeout=5s --retries=3 \
    CMD wget -q --spider http://localhost:8006/healthz || exit 1

CMD ["/app/rusty-seat-service"]
