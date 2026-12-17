# Changelog

## 0.3.0 — in progress

下一轮“生产可用”工作在此汇总。最终发布说明会在合并与打 tag 前补全。0.3 的工作分支是 `feat/0.3-production`。

## 0.2.0 — 2026-12-18

- 多文件模块 `use "path";` 与内嵌 `std/list`、`std/str`、`std/test`；跨文件诊断与多源码 `.k0c`。
- 泛型名义 ADT、`match` 模式匹配、预置 `Option(a)` / `Result(a,e)`、保守穷尽检查 `E0213` 与运行期 `E0414`。
- 可恢复错误内建 `tryToInt`、`tryReadFile`、`tryWriteFile`、`get`、`eprint`、`getEnv`。
- `k0 test` 文件级测试运行器与 `std/test` 断言；9 个 CLI 子命令（0.3 还会继续扩展）。
- 字节码 v3（源码列表、构造器表、`TestCtor`/`GetField`/`MatchFail`），41 个登记错误码。
- VM 常数因子优化（`b190f25`）：六个负载 1.14–1.31×；文档与基准在 `bench/`。
- 49 项测试、clippy `-D warnings` 与 fmt 检查通过；独立审查修复了递归占位符泛化漏洞与深层 ADT 栈溢出。

## 0.1.0 — 2026-12-18

- 首个公开版本：表达式语言、HM 类型推断、字节码 VM、`k0 run/eval/check/types/fmt/compile/dis/spec/explain`。
- 7 个 token/运行基准、7 个示例、44 项测试；公开仓库与玩票声明。
