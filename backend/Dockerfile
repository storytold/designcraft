# syntax=docker/dockerfile:1
FROM rust:1.95-bookworm AS native
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libfontconfig1-dev libfreetype-dev liblcms2-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY crates crates
COPY apps/idml-render apps/idml-render
COPY cli cli
COPY xtask xtask
COPY assets assets
COPY licenses licenses
COPY LICENSE-APACHE LICENSE-MIT NOTICE ASSETS.md ./
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    CARGO_BUILD_JOBS=4 cargo build --locked --release -p idml-render -p designcraft-cli \
    && mkdir /native && cp target/release/idml-render target/release/designcraft-cli /native/

FROM python:3.13-slim-bookworm AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
    poppler-utils libfontconfig1 libfreetype6 liblcms2-2 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 designcraft \
    && useradd --uid 10001 --gid designcraft --no-create-home designcraft
WORKDIR /app
COPY backend/requirements.txt /app/backend/requirements.txt
RUN pip install --no-cache-dir --require-hashes -r backend/requirements.txt
COPY --from=native /native/ /usr/local/bin/
COPY backend/render_api /app/backend/render_api
COPY scripts /app/scripts
COPY LICENSE-APACHE LICENSE-MIT NOTICE ASSETS.md /app/
COPY licenses /app/licenses
COPY assets/fonts/OFL-*.txt /app/licenses/fonts/
RUN mkdir -p /app/tmp /app/test/output && chown -R 10001:10001 /app/tmp /app/test
ENV PYTHONPATH=/app/backend \
    TMPDIR=/app/tmp \
    PYTHONPYCACHEPREFIX=/app/tmp/pycache \
    PYTHONUNBUFFERED=1 \
    IDML_RENDER_BIN=/usr/local/bin/idml-render \
    DESIGNCRAFT_CLI_BIN=/usr/local/bin/designcraft-cli \
    IDML_API_DATA_DIR=/app/tmp/editorial-api \
    IDML_API_FINAL_DIR=/app/test/output/web-editorial \
    PDFTOPPM_BIN=/usr/bin/pdftoppm
USER 10001:10001
EXPOSE 8000
CMD ["python", "-m", "render_api", "--host", "0.0.0.0", "--port", "8000"]
