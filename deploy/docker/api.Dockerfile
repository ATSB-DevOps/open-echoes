# syntax=docker/dockerfile:1
FROM node:26-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1.100.1-slim-trixie@sha256:ad7ede69a91f2774ba938f9beeb7971568f056854f269b7be7b27cfb4d72062e AS api
WORKDIR /src
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY migrations/ migrations/
# The documents that are built into the program.
COPY docs/OPERATIONS.md docs/PILOT.md docs/DEVELOPMENT.md docs/CONTRACT.md docs/
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked --jobs 4 --bin echoes-api && cp target/release/echoes-api /echoes-api

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home echoes \
    && install -d -o echoes -g echoes -m 0700 /data
COPY --from=api /echoes-api /usr/local/bin/echoes-api
COPY --from=web /src/web/dist /srv/web
# The last one: memory of large requests (sound for Google) goes back to the system at once instead of staying with the process.
ENV ECHOES_WEB_DIR=/srv/web ECHOES_DATA_DIR=/data MALLOC_MMAP_THRESHOLD_=1048576
USER echoes
HEALTHCHECK --interval=15s --timeout=5s --start-period=30s CMD ["echoes-api","healthcheck"]
ENTRYPOINT ["echoes-api"]
