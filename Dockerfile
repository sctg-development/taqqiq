# Image of Taqqiq Explorer (linux/amd64, linux/arm64): sctg/taqqiq-explorer.
#
# Built natively on each architecture by the organisation's reusable workflow, from
# the same sources and lock files as the release archives. Base images are pinned by
# digest, so that rebuilding a tag gives the same result; Dependabot updates them.
#
# The image contains neither data nor the embedding model: both belong in the /data
# volume (see doc/07-operations.md).

# --- Stage 1: web page, embedded in the executable by stage 2 ---
FROM node:24-trixie-slim@sha256:fc3d17e5f2086c620cceb5410af6a7b1e44e6e3079865fbd991101784c896fe6 AS web
WORKDIR /web
# The lock file is copied first: dependencies are only fetched again when it changes.
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# --- Stage 2: server ---
FROM rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819 AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
COPY assets/ assets/
COPY --from=web /web/dist web/dist
# The slim image already has the C compiler needed by `ring` and `tract`.
RUN cargo build --release --locked

# --- Stage 3: what is published ---
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
# Only used by the two scripts below, before the server starts (see charts/).
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl openssl xz-utils \
 && rm -rf /var/lib/apt/lists/*
COPY LICENSE /usr/share/doc/taqqiq-explorer/LICENSE
COPY scripts/load-database.sh scripts/fetch-model.sh /usr/local/bin/
COPY --from=server /src/target/release/taqqiq-explorer /usr/local/bin/taqqiq-explorer
# An ordinary account: the server handles untrusted requests and needs no privilege.
# The number is fixed so that the rights of a mounted directory can be prepared.
RUN useradd --system --uid 10001 --no-create-home taqqiq \
 && install -d -o taqqiq -g taqqiq -m 700 /data \
 && taqqiq-explorer --version
USER taqqiq
VOLUME /data
EXPOSE 8443
# Any command of the program can follow the image name; `serve` is the default. The
# server must listen on every address of the container to be reachable from outside.
ENTRYPOINT ["taqqiq-explorer", "--data", "/data"]
CMD ["serve", "--address", "0.0.0.0"]
