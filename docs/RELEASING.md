# 构建、CI 与发布

K0 是 std-only 的 Rust 项目（`edition = "2024"`，本机验证 `rustc 1.100.1`）。

## 本机

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
cargo install --path . --force
k0 version
k0 test tests/
```

## GitHub Actions

- `.github/workflows/ci.yml`：在 Ubuntu、macOS、Windows 的最新 hosted runner 上跑 `cargo clippy --all-targets --locked -- -D warnings`、`cargo test --locked`、release 构建与本机 `k0 test tests/`；格式检查在 Ubuntu 上跑。工作流只使用官方 checkout/artifact/rust-cache 等标准 action，没有发布凭据依赖。
- `.github/workflows/release.yml`：推送 `v*` tag 时构建并在 GitHub Releases 上传 4 个 tar.gz：
  - `aarch64-apple-darwin`
  - `x86_64-apple-darwin`
  - `x86_64-unknown-linux-gnu`
  - `x86_64-pc-windows-msvc`
  
  同时生成 `SHA256SUMS`。发布 job 使用仓库的 `GITHUB_TOKEN`（`contents: write`）和 GitHub CLI。
- Windows 包使用 `.tar.gz`（包含 `k0.exe`）；三平台包都附带 `README.md`、`LICENSE`、`CHANGELOG.md`。

## 发布流程

1. 在 `main` 上确认 CI 通过：`git status` 干净、`git fetch origin`、`git rev-parse HEAD = origin/main`。
2. 更新 `Cargo.toml` / `Cargo.lock` 的版本与 `CHANGELOG.md`。
3. 提交并推送 `main`，再打并推送 `vX.Y.Z`（annotated tag）。
4. 等 `Release` workflow 完成；核对 GitHub Release 的 4 个包与 `SHA256SUMS`。
5. 本机 `cargo install --path . --force` 验证 `k0 version` 与 `k0 test tests/`。

## 兼容性

- `.k0c` 只保证同一字节码版本的读取；0.3 是 v4（0.2 是 v3）。不承诺跨不兼容版本升级，源码重新编译即可。
- 规范（`k0 spec`、`docs/SPEC.md`）、错误码表与字节码版本一起变更；错误码只新增/保持稳定，不重编号。
- 测试数量与基准数据在 README/bench 中记录；发布前以实际 `cargo test` 输出为准。
