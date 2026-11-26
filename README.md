# XBot

**XBot** 是一个采用 **Rust (Edition 2024)** 与 **DDD（领域驱动设计）+ 六边形架构（Ports & Adapters）** 实现的标准 **OneBot v11 北向网关**，配套基于 **Vue 3 + Tailwind CSS v4** 构建的 **Google Material Design 3 (Material You)** Web 管理控制台（`web/`）。

项目将对外标准接口与底层即时通讯协议彻底解耦：
- **北向（对外接口）**：完整实现 OneBot v11 协议引擎（25+ 标准与扩展动作、CQ 码编解码、确定性有符号 32 位 `message_id`、HTTP REST + `/_events` SSE、HTTP POST Webhook + `X-Signature` HMAC-SHA1 + 快速操作响应、正向/反向 WebSocket、无感热重载与实时信令抓包）。
- **南向（对内协议）**：通过纯领域端口 `ProtocolSession` 与 `ProtocolFactory` 抽象底层会话，不耦合任何私有/逆向协议细节。内置开箱即用的 `sandbox` 本地仿真适配器，以及预留了标准防腐层（ACL）契约的 `qq` 协议骨架，方便按需接入官方 OpenAPI、SDK 或其他 IM 平台（Telegram / Discord / Matrix / 飞书等）。

---

## 目录与 DDD 分层架构

```text
.
├── src/main.rs                           # 二进制启动入口 (xbot)
├── crates/
│   ├── xbot-domain/                      # 【领域层】纯领域核心（仅最小化依赖 serde / thiserror / tokio::sync 通道契约，零网络与存储实现）：实体、值对象、领域事件、南向/仓储端口 Trait
│   ├── xbot-app/                         # 【应用层】ProtocolRegistry 协议注册表、BotOrchestrator 多实例生命周期编排
│   ├── xbot-infra/                       # 【基础设施层】SQLite WAL 消息仓库、JSON 配置仓储、Scrypt + TOTP 2FA、日志中心
│   ├── xbot-onebot/                      # 【北向适配层】标准 OneBot v11 动作分发、事件转换与四类网络适配器
│   ├── xbot-server/                      # 【接口表现层】Axum 管理端 REST / SSE API 与 web/dist 静态资源托管
│   └── adapters/
│       ├── xbot-adapter-sandbox/         # 【南向协议适配器】本地内存全链路仿真协议 (protocol = "sandbox")
│       └── xbot-adapter-qq/              # 【南向协议骨架】QQ 防腐层契约骨架 (protocol = "qq"，不内置闭源协议细节)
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

## 如何扩展新的南向协议适配器

只需新建一个独立的适配器 Crate（例如 `crates/adapters/xbot-adapter-telegram`），实现 `xbot-domain` 中的两个核心 Trait 即可自动接入整个 OneBot v11 网关与 `web/` 动态表单：

1. **实现 `ProtocolSession`**：将目标平台的连接生命周期、联系人/群列表查询、消息收发映射为统一的领域模型（`MessageElement`、`DomainEvent`、`MessageReceipt`）。
2. **实现 `ProtocolFactory`**：通过 `descriptor()` 声明协议 ID、显示名称与所需的动态表单字段（`ProtocolFieldSpec`），前端「新建机器人实例」对话框会自动渲染对应输入框。
3. **注册到 `ProtocolRegistry`**：在 `xbot-server` 初始化时调用 `registry.register(Arc::new(MyProtocolFactory))`，无需改动任何 OneBot v11 北向代码或前端页面。

---

## 快速开始

### 1. 构建前端控制台 (`web/`)

```bash
cd web
pnpm install
pnpm run build
cd ..
```

### 2. 编译并启动 XBot 服务端

```bash
# 可通过环境变量或 CLI 参数指定初始管理员密码、监听地址与目录
XBOT_WEB_PASSWORD="YourStrongPassword123!" \
XBOT_HOST="127.0.0.1" \
XBOT_PORT="5099" \
cargo run --release -- --host 127.0.0.1 --port 5099 --data-dir . --web-dist web/dist
```

常用 CLI 参数与环境变量说明（可执行 `cargo run -- --help` 查看完整帮助）：
- `--host <ADDR>` / `XBOT_HOST`：Web 控制台监听地址（默认 `127.0.0.1`）
- `--port <PORT>` / `XBOT_PORT`：Web 控制台监听端口（默认 `5099`）
- `--data-dir <PATH>`（别名 `--dir`）/ `XBOT_DATA_DIR`：工作数据根目录（包含 `config/` 与 `data/`，默认 `.`）
- `--web-dist <PATH>` / `XBOT_WEB_DIST`：前端静态产物目录（默认 `web/dist`）
- `--help` (`-h`) / `--version` (`-V`)：打印命令行帮助或版本信息
- `XBOT_WEB_PASSWORD`：首次初始化时的管理员密码（满足强度要求时无需强制改密）
- `XBOT_TRUST_PROXY`：设为 `1` 或 `true` 时，登录限流信任反向代理传入的 `X-Forwarded-For` 客户端 IP（默认关闭，仅使用直连对端 Socket IP）
- `XBOT_CORS_ORIGIN`：可选允许的跨域来源列表（默认同源严格策略）

若未设置 `XBOT_WEB_PASSWORD`，首次启动时会自动生成高强度随机密码并仅通过标准错误流（`stderr`）打印在终端提示中（哈希持久化于 `config/web.json`，且首次登录后需修改初始密码）。

打开浏览器访问 `http://127.0.0.1:5099`：
1. 使用管理员密码登录 **Google Material Design 3** 控制台。
2. 在「总览」或「机器人实例」页面点击 **快速创建沙盒实例**（或按协议参数创建多协议实例）。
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

# 前端类型检查与生产构建
cd web && pnpm run build
```
