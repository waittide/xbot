# ntqq_protocol_rs (SnowLagrange)

基于纯 Rust 异步架构实现的 **NTQQ 协议机器人运行时 + OneBot v11 标准网关 + Vue 3 现代化 Web 管理界面**。

- **协议核心参照 [LagrangeDev/Lagrange.Core](https://github.com/LagrangeDev/Lagrange.Core) (`v2`)**：完整实现 QQ 16 轮大端 TEA 密码、Secp192K1 / Prime256V1 ECDH 密钥协商、AES-256-GCM 负载加解密、Service / SSO / OIDB 三层二进制封包、WtLogin 扫码与快速重连、消息收发/撤回/合并转发，以及 NTV2 RichMedia + BDH Highway 多媒体上传下载。
- **OneBot 运行时参照 [TomyJan/SnowLuma](https://github.com/TomyJan/SnowLuma)，Web 控制台遵循 Google Material Design 3（Material You）规范**：实现 SHA-1 确定性有符号 32 位 `message_id`、CQ 码与消息段数组双向编解码、SQLite WAL 消息/媒体/表情回应持久化、四大网络适配器热重载，以及支持任意种子色动态 OKLCH 色调派生、5 级 `Surface Container` 容器层级与自适应 `Navigation Rail` / `Navigation Drawer` / `Bottom Bar` 的 Vue 3 Material 3 管理控制台。

---

## 目录结构

```text
ntqq_protocol_rs/
├── Cargo.toml                  # Rust Workspace 配置 (Edition 2024)
├── src/main.rs                 # CLI 启动入口 (默认监听 127.0.0.1:5099)
├── crates/
│   ├── ntqq-core/              # 纯 Rust NTQQ v2 协议核心库
│   │   └── src/
│   │       ├── crypto/         # TEA, Secp192K1/Prime256V1 ECDH, AES-GCM, Zlib, Digest
│   │       ├── frame/          # ServicePacker, SsoPacker, OidbPacker
│   │       ├── proto/          # Prost Protobuf 协议结构定义 (免外部 protoc 依赖)
│   │       ├── wtlogin.rs      # TransEmp12/18/31 扫码登录 & WtLogin 0x0825/0x0810/0x0812
│   │       ├── services.rs     # 好友/群列表、群管、戳一戳、表情回应、NTV2 RichMedia & Highway
│   │       └── client.rs       # BotContext (支持真实 MSF TCP 网络模式与本地 Sandbox 沙盒模式)
│   ├── ntqq-onebot/            # OneBot v11 标准接入层与通信适配器
│   │   └── src/
│   │       ├── cq.rs           # CQ 码与 OneBot Segment 数组双向解析/转义
│   │       ├── message_id.rs   # SHA-1 确定性有符号 32 位 message_id 映射
│   │       ├── store.rs        # SQLite WAL 消息历史、媒体索引与统计清理
│   │       ├── actions.rs      # 25+ 标准与扩展 OneBot Action 分发及 Schema 元数据目录
│   │       └── adapters/       # HTTP Server (+SSE)、HTTP Webhook (+HMAC)、正向 WS、反向 WS
│   └── ntqq-server/            # 多账号生命周期管理、鉴权安全与 WebUI API 服务
│       └── src/
│           ├── auth.rs         # Scrypt 密码哈希、TOTP 2FA、一次性恢复码与会话限流
│           ├── logging.rs      # Tracing 环形缓冲采集与实时 SSE 日志推送
│           ├── manager.rs      # 多账号连接管理、扫码状态机与沙盒测试机器人工厂
│           └── webui.rs        # Axum WebUI REST/SSE 接口、QQ 头像缓存代理与 SPA 静态托管
└── webui/                      # Vue 3 + TypeScript + Vite + Tailwind CSS v4 管理前端
    └── src/
        ├── views/              # 登录、总览、账号实例、节点配置、实时日志、四合一调试台、系统设置
        └── components/         # AppLayout、可折叠 JsonTree、可视化 MessageBuilder
```

---

## 核心功能特性

### 1. OneBot v11 通信与动作支持
- **4 种热重载网络适配器**（配置保存即刻平滑重启，无需重启进程）：
  - **HTTP API 服务端 (`httpServers`)**：支持 `GET` / `POST /:action`、Bearer / Query `access_token` 鉴权、可选 `/_events` SSE 事件流与同端口 WebSocket 升级。
  - **正向 WebSocket 服务端 (`wsServers`)**：支持 `/`, `/api`, `/event`（`Universal` / `Api` / `Event` 角色），连接后自动下发 `meta_event.lifecycle.connect` 与定时心跳。
  - **反向 WebSocket 客户端 (`wsClients`)**：携带 `X-Self-ID`、`X-Client-Role` 与 `Authorization` 主动连接 NoneBot2 / Koishi / AstrBot 等框架，支持断线自动重连与双向 API 调用。
  - **HTTP POST Webhook (`httpClients`)**：支持 `X-Signature: sha1=...` HMAC-SHA1 请求体签名校验，并支持响应 JSON 快速操作（`reply`、`auto_escape`、`at_sender`、`delete`、`kick`、`ban`、`approve`）。
- **已实现动作目录**：
  - **账号与元信息**：`get_login_info`、`get_status`、`get_version_info`、`get_cookies`、`get_csrf_token`、`get_credentials`、`can_send_image`、`can_send_record`、`clean_cache`
  - **消息与多媒体**：`send_private_msg`、`send_group_msg`、`send_msg`、`delete_msg`、`get_msg`、`get_group_msg_history`、`get_friend_msg_history`、`get_forward_msg`、`send_group_forward_msg`、`send_private_forward_msg`、`send_forward_msg`、`get_image`、`get_record`、`set_msg_emoji_like`
  - **联系人与群组管理**：`get_friend_list`、`get_stranger_info`、`send_like`、`friend_poke`、`get_group_info`、`get_group_list`、`get_group_member_info`、`get_group_member_list`、`group_poke`、`set_group_kick`、`set_group_ban`、`set_group_whole_ban`、`set_group_admin`、`set_group_card`、`set_group_name`、`set_group_leave`、`set_group_special_title`、`set_friend_add_request`、`set_group_add_request`

### 2. Vue 3 Web 管理控制台（Google Material Design 3）
- **Material You 动态色彩与自适应导航**：默认采用 Google 蓝（`#0b57d0`）种子色，实时派生 `Primary`、`Secondary`、`Tertiary` 与 5 级 `Surface Container` 明暗/OLED 令牌；桌面端支持紧凑型 `Navigation Rail`（`56×32px` 胶囊指示器 + `FAB`）与展开式 `Navigation Drawer` 一键切换，移动端自动切换为底部 `Navigation Bar`。
- **总览看板 (`/`)**：实时展示在线账号数、适配器状态、主机 CPU/内存线性进度条与进程 RSS，空状态下支持一键创建本地沙盒测试机器人。
- **账号实例 (`/accounts`)**：支持 `Linux` / `MacOs` / `Windows` 协议扫码登录（`28px` 圆角 MD3 模态框 + `Segmented Button` + SSE 实时状态更新），以及离线可用的沙盒机器人创建、上下线与凭据清理。
- **节点配置 (`/config`)**：采用 MD3 `Primary Tabs` 与 `52×32px` 原生感 `Switch` 开关，按账号独立热重载 HTTP / 正反向 WS / Webhook 节点参数、随机 Token 生成与内置状态自检指令（默认 `#sl`）。
- **实时日志 (`/logs`)**：支持按 `TRACE` ~ `ERROR` 多选 `Filter Chips` 过滤、动态调节服务端采集等级、自动跟随与 `.log` 文件导出。
- **四合一调试台 (`/debug`)**：
  1. **动作测试台**：根据后端元数据自动渲染表单（自动拉取群组与好友下拉列表，`bool` 参数自动渲染为 MD3 `Switch`），支持切换原始 JSON 并测量耗时。
  2. **可视化消息构建器**：零手写 JSON/CQ 码编排文本、图片/语音/视频（内置本地文件一键上传填充 `file://`）、`@`提及、QQ 表情、回复与合并转发节点。
  3. **实时活动抓包**：通过 `/api/debug/stream` 实时捕获所有出入站 OneBot 事件与动作调用，内置「模拟收到群消息」按钮便于联调。
  4. **API 浏览器**：按分类检索所有支持的 OneBot 动作签名与参数说明，一键跳转至测试台。
- **系统设置 (`/settings`)**：Material You 种子色工作台（8 组预设 + 自定义取色器 + 色调实时预览）、管理员密码强度校验修改、TOTP 双因素认证（含二维码与一次性恢复码）、Lagrange Sign 网关地址实时同步与 SQLite 分表清理。

---

## 快速开始

### 环境要求
- **Rust**：`1.85+`（支持 Edition 2024）
- **Node.js & pnpm**：`Node.js 20+` 与 `pnpm`（用于构建前端静态产物）

### 1. 构建前端 WebUI

```bash
cd webui
pnpm install
pnpm run build
cd ..
```

构建产物输出至 `webui/dist/`，Rust 服务端启动时会自动检测并以 SPA 模式托管。

### 2. 启动服务端

```bash
# 可选：预设初始管理员密码（若不设置，首次启动会在终端日志自动生成随机密码）
export NTQQ_WEBUI_PASSWORD="AdminPassword123!"

cargo run --release -- --host 127.0.0.1 --port 5099 --dir .
```

打开浏览器访问 `http://127.0.0.1:5099` 即可进入管理界面。

### 命令行参数与环境变量

| 参数 / 环境变量 | 默认值 | 说明 |
| --- | --- | --- |
| `--host` / `NTQQ_HOST` | `127.0.0.1` | WebUI HTTP 监听地址 |
| `--port` / `NTQQ_PORT` | `5099` | WebUI HTTP 监听端口 |
| `--dir` / `--data-dir` | `.` | 运行时配置（`config/`）与数据（`data/`）根目录 |
| `NTQQ_WEBUI_PASSWORD` | 随机生成 | 首次初始化 `config/webui.json` 时使用的初始密码 |
| `NTQQ_SIGN_URL` | Lagrange 默认网关 | NTQQ SSO 请求签名服务地址 |

---

## 开发与测试验证

```bash
# Rust 代码格式检查、Clippy 严格静态检查与全量单元/集成测试
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 前端 TypeScript 类型检查与构建验证
cd webui && pnpm run build
```

---

## 致谢与免责声明

- 协议层加解密、封包结构与 OIDB 业务实现参考自 [LagrangeDev/Lagrange.Core](https://github.com/LagrangeDev/Lagrange.Core)。
- OneBot v11 运行时存储模型、API 调试交互与雪琉主题视觉规范参考自 [TomyJan/SnowLuma](https://github.com/TomyJan/SnowLuma)。
- 本项目仅用于网络协议学习、自动化测试与即时通讯机器人架构研究，请勿用于任何违反法律法规或服务条款的用途。
