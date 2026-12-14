# syntax=docker/dockerfile:1.7

# 默认使用国内可访问的镜像源；海外或 GitHub Actions 通过 build-arg 覆盖。
ARG REGISTRY=docker.m.daocloud.io

# 前端构建。前端不依赖目标架构，固定用构建机架构，避免多架构发布时重复构建。
FROM --platform=$BUILDPLATFORM ${REGISTRY}/library/node:20-bookworm-slim AS web-builder

ARG NPM_REGISTRY=https://registry.npmmirror.com
ENV NPM_CONFIG_REGISTRY=${NPM_REGISTRY}
WORKDIR /app
# 不用 corepack：旧版 Node 镜像里的 corepack 可能因签名密钥过期无法下载 pnpm 8。
RUN --mount=type=cache,target=/root/.npm \
    npm install -g pnpm@8.15.9 --registry="${NPM_REGISTRY}"
COPY package.json pnpm-lock.yaml ./
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    pnpm install --frozen-lockfile --registry="${NPM_REGISTRY}"
COPY index.html vite.config.ts uno.config.ts tsconfig*.json ./
COPY src ./src
COPY public ./public
ARG APP_VERSION=dev
ENV APP_VERSION=$APP_VERSION
RUN pnpm run build

# Rust 服务端构建
# 与 CI 的 stable 工具链保持同一代次；固定小版本，避免浮动标签在构建时悄悄升级。
FROM ${REGISTRY}/library/rust:1.100-bookworm AS rust-builder

ARG APP_VERSION=dev
ARG APT_MIRROR=mirrors.tuna.tsinghua.edu.cn
ARG CARGO_MIRROR=sparse+https://rsproxy.cn/index/
ARG TARGETARCH
ENV APP_VERSION=$APP_VERSION \
    CARGO_HOME=/usr/local/cargo \
    CARGO_NET_RETRY=5 \
    CARGO_HTTP_TIMEOUT=60

RUN set -eux; \
    if [ -n "${APT_MIRROR}" ]; then \
        if [ -f /etc/apt/sources.list.d/debian.sources ]; then \
            sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" /etc/apt/sources.list.d/debian.sources; \
        fi; \
        if [ -f /etc/apt/sources.list ]; then \
            sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" /etc/apt/sources.list; \
        fi; \
    fi; \
    apt-get update; \
    apt-get install -y --no-install-recommends pkg-config libssl-dev; \
    rm -rf /var/lib/apt/lists/*

RUN set -eux; \
    if [ -n "${CARGO_MIRROR}" ]; then \
        mkdir -p "${CARGO_HOME}"; \
        printf '[source.crates-io]\nreplace-with = "mirror"\n[source.mirror]\nregistry = "%s"\n' "${CARGO_MIRROR}" > "${CARGO_HOME}/config.toml"; \
    fi

WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# target 缓存按架构隔离，避免 amd64/arm64 并发构建时互相覆盖。
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/app/target,id=cargo-target-${TARGETARCH} \
    cargo build --release --locked -p jmcomic-server \
    && strip target/release/jmcomic-server \
    && cp target/release/jmcomic-server /tmp/jmcomic-server

# 运行时
FROM ${REGISTRY}/library/debian:bookworm-slim

ARG APT_MIRROR=mirrors.tuna.tsinghua.edu.cn
ARG APP_VERSION=dev
LABEL org.opencontainers.image.title="JMComic Downloader" \
      org.opencontainers.image.version="${APP_VERSION}"

RUN set -eux; \
    if [ -n "${APT_MIRROR}" ]; then \
        if [ -f /etc/apt/sources.list.d/debian.sources ]; then \
            sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" /etc/apt/sources.list.d/debian.sources; \
        fi; \
        if [ -f /etc/apt/sources.list ]; then \
            sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" /etc/apt/sources.list; \
        fi; \
    fi; \
    apt-get update; \
    apt-get install -y --no-install-recommends ca-certificates libssl3 tzdata curl; \
    rm -rf /var/lib/apt/lists/*; \
    useradd --system --uid 1000 --home-dir /data --shell /usr/sbin/nologin jmcomic; \
    mkdir -p /data /app/web; \
    chown -R jmcomic:jmcomic /data /app

COPY --from=rust-builder /tmp/jmcomic-server /usr/local/bin/jmcomic-server
COPY --from=web-builder /app/dist /app/web
COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod 0755 /usr/local/bin/entrypoint.sh

ENV DATA_DIR=/data \
    DOWNLOAD_DIR=/data/downloads \
    EXPORT_DIR=/data/exports \
    TEMP_DIR=/data/tmp \
    LOG_DIR=/data/logs \
    DB_PATH=/data/db/jmcomic.db \
    SECRETS_DIR=/data/secrets \
    STATIC_DIR=/app/web \
    PORT=9063 \
    PUID=1000 \
    PGID=1000 \
    DATA_CHOWN=auto \
    TZ=Asia/Shanghai

VOLUME ["/data"]
EXPOSE 9063
# 入口脚本以 root 修正 /data 属主后，用 setpriv 降权到 PUID:PGID 运行服务；不用 root 启动时会直接透传。

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD if [ -n "$SERVER_ADDR" ]; then port="${SERVER_ADDR##*:}"; else port="${PORT:-9063}"; fi; curl -fsS "http://127.0.0.1:${port}/health" || exit 1

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
