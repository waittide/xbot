# syntax=docker/dockerfile:1
#
# XBot 容器镜像（多阶段）：
#   1. web     —— 构建 Vue 3 控制台，产物写入 web/dist
#   2. build   —— 用 stable 工具链分层缓存依赖并编译 xbot 二进制
#   3. runtime —— debian-slim 运行镜像，只带 ca-certificates 与 tzdata
#
# 工作目录在镜像内固定为 /data（其下自动维护 config/ 与 data/），可用环境变量 XBOT_DATA_DIR 覆盖；
# 把它挂到宿主机任意路径即可完成持久化，见仓库根目录 docker-compose.yml。

# ---------- 1. 前端 ----------
FROM node:22-bookworm-slim AS web

RUN corepack enable && corepack prepare pnpm@10 --activate
WORKDIR /app/web
# 先只拷贝依赖清单：清单不变时 pnpm install 这层可命中缓存
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

# ---------- 2. 后端 ----------
FROM rust:1-bookworm AS build
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates/xbot-domain/Cargo.toml crates/xbot-domain/Cargo.toml
COPY crates/xbot-app/Cargo.toml crates/xbot-app/Cargo.toml
COPY crates/xbot-infra/Cargo.toml crates/xbot-infra/Cargo.toml
COPY crates/xbot-onebot/Cargo.toml crates/xbot-onebot/Cargo.toml
COPY crates/xbot-server/Cargo.toml crates/xbot-server/Cargo.toml
COPY crates/adapters/xbot-adapter-sandbox/Cargo.toml crates/adapters/xbot-adapter-sandbox/Cargo.toml
COPY crates/adapters/xbot-adapter-qq/Cargo.toml crates/adapters/xbot-adapter-qq/Cargo.toml

# 先用空壳源码编译一遍，把第三方依赖（含 bundled sqlite）固化进这一层；
# 之后只改业务代码时，依赖无需重编。
RUN mkdir -p src \
 && echo 'fn main() {}' > src/main.rs \
 && for dir in \
      crates/xbot-domain \
      crates/xbot-app \
      crates/xbot-infra \
      crates/xbot-onebot \
      crates/xbot-server \
      crates/adapters/xbot-adapter-sandbox \
      crates/adapters/xbot-adapter-qq; do \
      mkdir -p "$dir/src" && : > "$dir/src/lib.rs"; \
    done \
 && cargo build --release --locked \
 && rm -rf src crates/*/src crates/adapters/*/src

COPY src ./src
COPY crates ./crates
# COPY 会保留源文件的 mtime，而源码通常早于上一步 dummy 构建的产物；
# 不 touch 的话 cargo 可能判定 dummy 产物仍然新鲜而跳过真实编译。
RUN find src crates -type f -exec touch {} + \
 && cargo build --release --locked \
 && cp target/release/xbot /usr/local/bin/xbot

# ---------- 3. 运行时 ----------
FROM debian:bookworm-slim AS runtime

# ca-certificates：南向协议与 Webhook HTTPS 校验需要系统根证书
# tzdata：日志与运行时间戳按 TZ 本地时区输出依赖它
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tzdata \
 && rm -rf /var/lib/apt/lists/*

# 非 root 运行，UID/GID 固定 1000：挂载宿主机目录时需保证该属主
RUN useradd --uid 1000 --user-group --create-home --shell /usr/sbin/nologin xbot \
 && mkdir -p /data /usr/share/xbot/web \
 && chown xbot:xbot /data

COPY --from=build /usr/local/bin/xbot /usr/local/bin/xbot
COPY --from=web /app/web/dist /usr/share/xbot/web

# 容器内默认监听全网卡 5099，工作目录 /data（持久化 config/ 与 data/）
ENV XBOT_HOST=0.0.0.0 \
    XBOT_PORT=5099 \
    XBOT_DATA_DIR=/data \
    XBOT_WEB_DIST=/usr/share/xbot/web
VOLUME ["/data"]
EXPOSE 5099
USER xbot

ENTRYPOINT ["/usr/local/bin/xbot"]
CMD ["serve"]
