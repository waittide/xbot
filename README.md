# XBot

[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202024-orange.svg)](Cargo.toml)
[![Vue](https://img.shields.io/badge/web-Vue%203%20%2B%20Vite%20%2B%20Tailwind-42b883.svg)](web)
[![Docker](https://img.shields.io/badge/ghcr.io-xbot-2496ed.svg)](https://github.com/waittide/xbot/pkgs/container/xbot)

**XBot** 是一个采用 **Rust (Edition 2024)** 与 **DDD（领域驱动设计）+ 六边形架构（Ports & Adapters）** 实现的标准 **OneBot v11 北向网关**，配套基于 **Vue 3 + Tailwind CSS v4** 构建的 **Google Material Design 3 (Material You)** Web 管理控制台（`web/`）。

项目将对外标准接口与底层即时通讯协议彻底解耦：
- **北向（对外接口）**：完整实现 OneBot v11 协议引擎（25+ 标准与扩展动作、CQ 码编解码、确定性有符号 32 位 `message_id`、HTTP REST + `/_events` SSE、HTTP POST Webhook + `X-Signature` HMAC-SHA1 + 快速操作响应、正向/反向 WebSocket、无感热重载与实时信令抓包）。
- **南向（对内协议）**：通过纯领域端口 `ProtocolSession` 与 `ProtocolFactory` 抽象底层会话，内置完整实现的原生 **`qq`（NTQQ Linux / MacOs / Windows）** 桌面协议适配器与开箱即用的 **`sandbox`** 本地内存仿真适配器，同时方便按需横向扩展其他 IM 平台（Telegram / Discord / Matrix / 飞书等）。

---

## 目录与 DDD 分层架构

```text
.
├── src/main.rs                           # 二进制启动入口 (xbot)
├── crates/
│   ├── xbot-domain/                      # 【领域层】纯领域核心（仅最小化依赖 serde / thiserror / tokio::sync 通道契约，零网络与存储实现）：实体、值对象、领域事件、南向/仓储端口 Trait
│   ├── xbot-app/                         # 【应用层】ProtocolRegistry 协议注册表、BotOrchestrator 多实例生命周期与热重挂载编排
│   ├── xbot-infra/                       # 【基础设施层】SQLite WAL 消息仓库、JSON 配置仓储、Scrypt + TOTP 2FA、日志中心
│   ├── xbot-onebot/                      # 【北向适配层】标准 OneBot v11 动作分发、事件转换与四类网络适配器
│   ├── xbot-server/                      # 【接口表现层】Axum 管理端 REST / SSE API、QQ 登录会话路由与 web/dist 静态资源托管
│   └── adapters/
│       ├── xbot-adapter-sandbox/         # 【南向协议适配器】本地内存全链路仿真协议 (protocol = "sandbox")
│       └── xbot-adapter-qq/              # 【南向协议适配器】原生 NTQQ Linux/PC 协议栈实现 (protocol = "qq")
└── web/                                  # 【前端控制台】Vue 3.5 + TypeScript + Google Material Design 3 动态主题界面
```

### 依赖流向（严格单向依赖领域核心）

```text
                  +-----------------------+
                  |      xbot-server      |  (Axum Web API + SPA 托管)
                  +-----------+-----------+
                              |
                  +-----------v-----------+
                  |       xbot-app        |  (BotOrchestrator + ProtocolRegistry)
                  +---+-------+-------+---+
                      |       |       |
        +-------------+       |       +---------------+
        |                     |                       |
+-------v-------+     +-------v-------+     +---------v---------+
|  xbot-onebot  |     |  xbot-infra   |     | xbot-adapter-*    |
| (北向 OneBot) |     | (SQLite/Auth) |     | (sandbox / qq ..) |
+-------+-------+     +-------+-------+     +---------+---------+
        |                     |                       |
        +-------------+-------+-----------------------+
                      |
              +-------v-------+
              |  xbot-domain  |  (Pure Entities, ValueObjects, DomainEvents & Ports)
              +---------------+
```

---

## 原生 QQ (NTQQ Linux/PC) 南向适配器 (`xbot-adapter-qq`)

内置 `protocol = "qq"` 原生桌面端协议适配器，对齐 NTQQ Linux / MacOs / Windows 协议栈并接入完整 OneBot v11 网关流水线：

- **多模式安全登录向导**：
  - **手机扫码登录（推荐）**：通过 `wtlogin.trans_emp`（`TransEmp31` / `TransEmp12`）实时生成 SVG 二维码并轮询扫码确认状态，授权后自动执行 `wtlogin.login (0x0810)` 票据签发与 `SsoInfoSync` 上线。
  - **账号密码登录 + 人工验证码回填 + 新设备扫码验证**：基于 ECDH `SsoKeyExchange` 与 `SsoNTLoginPasswordLogin`；遇到滑块验证（`LOGIN_ERROR_PROOF_WATER`）时引导用户在浏览器新标签页手动完成验证并粘贴 `ticket` 与 `randStr`；遇到新设备保护（`LOGIN_ERROR_NEW_DEVICE`）时自动拉取 `oidb_0xc9e_8` 安全二维码并轮询触发 `SsoNTLoginNewDeviceLogin`。明文密码在内存中计算哈希后立即擦除，**绝不落盘存储明文密码**。
  - **离线实例预建与无缝重登**：支持预先创建离线 QQ 实例先行配置 OneBot 端口；已存在实例重新扫码或密码验证上线时，自动热切换底层 `ProtocolSession` 并保留原 `OneBotConfig` 监听端口与 SQLite 历史消息库。
- **Keystore 会话持久化与 EasyLogin 自动重连**：
  - 登录票据（`D2`、`D2Key`、`A2`、`A1`、`Uid`、`SKey`/`PsKey`）原子化保存在 `data/<bot_id>/keystore.json`，未完成认证的悬空登录会话具备 5 分钟 TTL 与最多 32 个并发上限自动回收机制。
  - 实例启动或重连时优先使用 `D2 + A2` 直连 `SsoInfoSync` 快速恢复（维持 `Alive` 与 270s `SsoHeartBeat` 心跳）；若会话票据过期且存在 `A1` 令牌，自动回退执行 `KeyExchange` + `SsoNTLoginEasyLogin` 快捷免密续期并刷新 Keystore。
- **子协议端、本地 `ntqq-sign` 签名容器与 `/appinfo` 自动同步**：
  - `subProtocol`：可选 `Linux`（默认，内置对齐 `3.2.35-54395` / `54395` / `SubAppId=537391511`）、`MacOs`、`Windows` 客户端 AppInfo 标识。
  - **本地 Docker 签名服务 (`ntqq-sign`)**：由 `/data/app/docker/var/compose.yaml` 中的 `ntqq-sign` 服务提供，默认监听 `http://127.0.0.1:13006`（可通过 `docker compose -f /data/app/docker/var/compose.yaml up -d --no-deps ntqq-sign` 独立拉起），同时暴露经典 Lagrange `/api/sign`、`Lagrange.Milky` `/sign/sec-sign` 与 `/api/sign/appinfo` 端点。
  - `signServerUrl` 与 `signServerToken`：留空时按 `显式配置 -> XBOT_QQ_SIGN_URL / XBOT_QQ_SIGN_TOKEN 环境变量 -> http://127.0.0.1:13006/api/sign` 顺序解析；无缝兼容经典 `{ cmd, seq, src, uin }`（`value` / `data` / 扁平 JSON）与 Milky `/sec-sign` 方言及 `Authorization: Bearer <token>` 鉴权（`signServerToken` 在日志 `Debug` 与 REST API 响应中均自动掩码为 `[REDACTED]`）。
  - **动态 `/appinfo` 同步与关键登录指令 Fail-Fast 保护**：Linux 协议在扫码、连接及密码登录前会自动以 3s 超时探测签名服务的 `/appinfo` 接口并热同步 `CurrentVersion`、`AppClientVersion`、`SubAppId`、`Qua` 等客户端指纹；同时对 `wtlogin.trans_emp`、`wtlogin.login`、`SsoKeyExchange`、`SsoNTLoginPasswordLogin`、`SsoNTLoginEasyLogin` 等关键认证指令启用强制签名校验，若签名服务不可达、鉴权失败或返回空签名将立即返回可读的中文诊断错误，杜绝生成无签名二维码导致手机 QQ 弹出「请升级版本」拦截。
  - 同时支持自定义虚拟设备名 `deviceName`（默认 `XBot-Linux`）与 IPv6 MSF 接入点（`useIpv6`）。
- **完整 OneBot v11 全链路能力**：
  - **消息与富媒体**：支持群聊/私聊文本、系统表情、@提及、引用回复、JSON/XML 卡片、合并转发（`LongMsgSend` / `LongMsgRecv`）、消息撤回、群消息表情回应与戳一戳；支持图片、语音、短视频及群/私聊文件的 NTV2 富媒体申请与 BDH Highway 分块上传/下载解析（兼容本地路径、`file://`、`http(s)://`、`base64://`）。
  - **联系人与群务管理**：支持好友列表、陌生人资料、群列表、群成员、群系统通知查询，资料卡点赞，群成员踢出、单人/全员禁言、管理员设置、群名片/群名称/专属头衔修改、退群，加好友/加群请求审批，以及平台 Cookies 与 `SKey` BKN CSRF Token 获取。

---

## 如何扩展新的南向协议适配器

只需新建一个独立的适配器 Crate（例如 `crates/adapters/xbot-adapter-telegram`），实现 `xbot-domain` 中的两个核心 Trait 即可自动接入整个 OneBot v11 网关与 `web/` 动态表单：

1. **实现 `ProtocolSession`**：将目标平台的连接生命周期、联系人/群列表查询、消息收发映射为统一的领域模型（`MessageElement`、`DomainEvent`、`MessageReceipt`）。
2. **实现 `ProtocolFactory`**：通过 `descriptor()` 声明协议 ID、显示名称与所需的动态表单字段（`ProtocolFieldSpec`），前端「新建机器人实例」对话框会自动渲染对应输入框。
3. **注册到 `ProtocolRegistry`**：在 `xbot-server` 初始化时调用 `registry.register(MyProtocolFactory)`，无需改动任何 OneBot v11 北向代码或前端页面。

---

## 快速开始

### 使用 Docker（推荐）

多架构镜像（`linux/amd64`、`linux/arm64`）由 GitHub Actions 自动构建并推送到 GHCR：`main` 分支滚动发布 `dev`（每次推送更新并附 `sha-<提交>` 标签），打语义化标签发布对应版本号并更新 `latest`。

```bash
# 工作数据落在宿主机 ./data（自动维护 config/ 与 data/）；容器以 uid/gid 1000 运行，首次挂载需先授权
mkdir -p ./data && sudo chown -R 1000:1000 ./data

docker run -d --name xbot \
  -p 5099:5099 \
  -e TZ=Asia/Shanghai \
  -v "$PWD/data:/data" \
  ghcr.io/waittide/xbot:latest
```

仓库根目录提供了等价的 `docker-compose.yml`，执行 `docker compose up -d` 即可启动（首次未设置 `XBOT_WEB_PASSWORD` 时可通过 `docker compose logs -f` 查看初始密码）；将 `image` 替换为 `build: .` 即可改为从源码本地构建。若在控制台启用了独立的 OneBot v11 HTTP / 正向 WS 端口，请将对应网关监听地址设为 `0.0.0.0` 并在容器中一并映射该端口。启动时会自动自检工作目录可写权限，属主不匹配时将直接提示需要执行的 `chown` 命令。

### 从源码构建

#### 1. 构建前端控制台 (`web/`)

```bash
cd web
pnpm install
pnpm run build
cd ..
```

#### 2. 编译并启动 XBot 服务端

```bash
# 可通过环境变量或 CLI 参数指定初始管理员密码、监听地址与目录
XBOT_WEB_PASSWORD="YourStrongPassword123!" \
XBOT_HOST="127.0.0.1" \
XBOT_PORT="5099" \
cargo run --release -- serve --host 127.0.0.1 --port 5099 --data-dir . --web-dist web/dist
```

常用 CLI 子命令、参数与环境变量说明（可执行 `cargo run -- --help` 查看完整帮助）：
- `serve`：启动 XBot 网关与 Web 控制台（省略子命令时默认等价于 `serve`）
- `--host <ADDR>` / `XBOT_HOST`：Web 控制台监听地址（默认 `127.0.0.1`）
- `--port <PORT>` / `XBOT_PORT`：Web 控制台监听端口（默认 `5099`）
- `--data-dir <PATH>`（别名 `--dir`）/ `XBOT_DATA_DIR`：工作数据根目录（包含 `config/` 与 `data/`，默认 `.`）
- `--web-dist <PATH>` / `XBOT_WEB_DIST`：前端静态产物目录（默认 `web/dist`）
- `--help` (`-h`) / `--version` (`-V`)：打印命令行帮助或版本信息
- `XBOT_WEB_PASSWORD`：首次初始化时的管理员密码（满足强度要求时无需强制改密）
- `XBOT_TRUST_PROXY`：设为 `1` 或 `true` 时，登录限流信任反向代理传入的 `X-Forwarded-For` 客户端 IP（默认关闭，仅使用直连对端 Socket IP）
- `XBOT_CORS_ORIGIN`：可选允许的跨域来源列表（默认同源严格策略）
- `XBOT_QQ_SIGN_URL`：QQ 南向适配器全局默认 HTTP 签名服务地址（当实例未显式填写 `signServerUrl` 时生效，未设置时默认 `http://127.0.0.1:13006/api/sign`）
- `XBOT_QQ_SIGN_TOKEN`：QQ 南向适配器全局默认签名服务 Bearer Token（当实例未显式填写 `signServerToken` 时生效）

若未设置 `XBOT_WEB_PASSWORD`，首次启动时会自动生成高强度随机密码并仅通过标准错误流（`stderr`）打印在终端提示中（哈希持久化于 `config/web.json`，且首次登录后需修改初始密码）。

打开浏览器访问 `http://127.0.0.1:5099`：
1. 使用管理员密码登录 **Google Material Design 3** 控制台。
2. 在「总览」或「机器人实例」页面点击 **接入 QQ 实例**（打开扫码 / 账号密码 / 离线预建三合一向导）或 **快速创建沙盒实例**。
3. 在「OneBot 网关」页面按实例独立开启 HTTP REST / SSE / Webhook / 正向 WS / 反向 WS 节点并无感热重载。
4. 在「调试控制台」测试 25+ OneBot v11 动作、可视化拼装消息段、注入模拟入站事件（如 `#xbot`）并实时抓包查看报文。

---

## 开发与验证命令

```bash
# 代码格式检查
cargo fmt --all -- --check

# 静态检查（零警告要求）
cargo clippy --workspace --all-targets -- -D warnings

# 运行全工作区单元与端到端集成测试
cargo test --workspace

# 针对本地运行的 ntqq-sign 容器 (127.0.0.1:13006) 与腾讯 MSF 执行实网扫码签名联调验证
cargo test -p xbot-adapter-qq -- --ignored --nocapture

# 前端类型检查与生产构建
cd web && pnpm run build
```
