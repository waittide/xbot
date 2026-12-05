# XBot Agent Guidelines

## 分支与 Worktree 开发规范（必须遵守）

- **禁止在 `main` 分支直接进行日常开发和提交。**
  - 仓库根目录（`/data/code/github/waittide/xbot`）固定检出 `main`，仅用于稳定发布、合入 `dev` 及打 `v*` 发布 tag。
- **所有日常开发、重构、修复与提交必须在 `.worktree/dev`（`dev` 分支）中完成。**
  - 即使当前会话默认工作目录（cwd）在仓库根目录（`main`），在修改代码、运行构建测试或执行 `git commit` 前，**必须先检查分支并切换到 `.worktree/dev` 下操作**（所有文件读写与命令路径均以 `.worktree/dev` 为准）。
  - 动工前建议先确认：`git -C .worktree/dev branch --show-current` 应为 `dev`。
  - 如 `.worktree/dev` 不存在，先用 `git worktree add .worktree/dev dev` 创建。
- **同步与发版流程：**
  - 若 `dev` 落后于 `main`，先在 `.worktree/dev` 中同步最新 `main`（`git merge --ff-only main` 或 `git rebase main`）。
  - 仅在用户明确要求合入主干或发版时，才将 `dev` 合并回 `main`、更新版本号并打 `v*` tag。

## 提交与验证规范

- 提交遵循 Conventional Commits，按功能点拆分为清晰的原子提交。
- Rust workspace 使用 Edition 2024（注意 `gen` 为保留关键字），提交前在 `.worktree/dev` 中完成以下检查并消除 warning：
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
- Web 前端改动提交前在 `.worktree/dev` 中验证：
  - `pnpm --dir web run build`
