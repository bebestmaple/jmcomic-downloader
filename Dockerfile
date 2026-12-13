# syntax=docker/dockerfile:1

# 前端构建
FROM node:20-bookworm-slim AS web-builder
WORKDIR /app
# 不用 corepack：旧版 Node 镜像里的 corepack 可能因签名密钥过期无法下载 pnpm 8。
RUN npm install -g pnpm@8.15.9
COPY package.json pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY index.html vite.config.ts uno.config.ts tsconfig*.json ./
COPY src ./src
COPY public ./public
ARG APP_VERSION=dev
ENV APP_VERSION=$APP_VERSION
RUN pnpm run build

# Rust 服务端构建
FROM rust:1.96-bookworm AS rust-builder
ARG APP_VERSION=dev
ENV APP_VERSION=$APP_VERSION
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --locked -p jmcomic-server

# 运行时
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libssl3 tzdata curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 1000 --home-dir /data --shell /usr/sbin/nologin jmcomic \
    && mkdir -p /data /app/web \
    && chown -R jmcomic:jmcomic /data /app

COPY --from=rust-builder /app/target/release/jmcomic-server /usr/local/bin/jmcomic-server
COPY --from=web-builder /app/dist /app/web

ENV DATA_DIR=/data \
    DOWNLOAD_DIR=/data/downloads \
    EXPORT_DIR=/data/exports \
    TEMP_DIR=/data/tmp \
    LOG_DIR=/data/logs \
    DB_PATH=/data/db/jmcomic.db \
    SECRETS_DIR=/data/secrets \
    STATIC_DIR=/app/web \
    SERVER_ADDR=0.0.0.0:8080 \
    TZ=Asia/Shanghai

VOLUME ["/data"]
EXPOSE 8080
USER jmcomic

HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/health || exit 1

ENTRYPOINT ["jmcomic-server"]
