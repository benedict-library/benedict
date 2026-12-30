# Rust CLI with SQLite and PostgreSQL support.
FROM rust:1.93.1-slim-trixie@sha256:c0a38f5662afdb298898da1d70b909af4bda4e0acff2dc52aea6360a9b9c6956 AS core
WORKDIR /src/core
COPY core /src/core
COPY docs /src/docs
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/work-target,sharing=locked \
    touch src/main.rs && cargo build --locked --release --target-dir /work-target && cp /work-target/release/benedict /usr/local/bin/

# Readers for non-text shelf originals (read --pages): kordoc converts PDF, HWP, HWPX,
# DOCX, XLSX and images to Markdown and reads pages without a text layer with OCR.
FROM node:24.22.2-trixie-slim@sha256:0820eaa85e07d0490446dd01d14707e17e6108a36988cf374899cd057eb3812d AS readers
WORKDIR /opt/readers
COPY readers/package.json readers/package-lock.json readers/read.mjs readers/mail.mjs readers/fetch-models.mjs ./
# sharp (pictures for OCR) ships its native parts as optional packages: install only this machine's pair,
# at the versions sharp 0.35.6 names. The OCR models are fetched here and checked against their SHA-256.
RUN npm ci --omit=optional --ignore-scripts --no-audit --no-fund \
    && arch=$(dpkg --print-architecture | sed 's/amd64/x64/') \
    && npm install --no-save --omit=optional --ignore-scripts --no-audit --no-fund \
       "@img/sharp-linux-$arch@0.35.6" "@img/sharp-libvips-linux-$arch@1.3.5" \
    && find node_modules/onnxruntime-node/bin -mindepth 3 -maxdepth 3 -type d ! -name "$arch" -exec rm -r {} + \
    && node -e "require('sharp')" \
    && node fetch-models.mjs /opt/readers/models \
    && chmod -R a+rX /opt/readers

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS lexical
ENV LANG=C.UTF-8 LIBRARY_CONFIG=/data/library.json LIBRARY_DB=/data/library.sqlite3
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates postgresql-client git acl libstdc++6 && rm -r /var/lib/apt/lists/*
COPY --from=core /usr/local/bin/benedict /usr/local/bin/benedict
COPY --from=readers /usr/local/bin/node /usr/local/bin/node
COPY --from=readers /opt/readers /opt/readers
ENV BENEDICT_KORDOC=/opt/readers/node_modules/kordoc/dist/cli.js
ENV BENEDICT_READER=/opt/readers/read.mjs KORDOC_MODEL_CACHE=/opt/readers/models KORDOC_OFFLINE=1
COPY AGENTS.md /app/
COPY docs /app/docs
COPY examples /app/examples
# COPY keeps the checkout's file modes; a checkout made with a private umask must still be readable.
RUN chmod -R a+rX /app && mkdir /data && chown 10001:10001 /data
USER 10001:10001
ENTRYPOINT ["benedict"]
CMD ["--help"]

# The vector tag stays for installations that name it. Semantic search is part of the Rust CLI, so it is the same image.
FROM lexical AS vector

# The test environment: the Rust toolchain and the tools the tests run beside the library: Git, the ACL utilities and kill.
#   docker build --target test -t benedict-test .
#   docker run --rm -v "$PWD":/src benedict-test
FROM rust:1.93.1-slim-trixie@sha256:c0a38f5662afdb298898da1d70b909af4bda4e0acff2dc52aea6360a9b9c6956 AS test
RUN apt-get update && apt-get install -y --no-install-recommends git acl procps && rm -r /var/lib/apt/lists/*
WORKDIR /src/core
CMD ["cargo", "test", "--locked"]

FROM lexical
