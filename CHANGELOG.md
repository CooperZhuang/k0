# Changelog

## 0.3.1 — 2026-12-18

- **纯数值 AOT→C 原型**：`k0 aot [-o out.c] file.k0`，`src/aot.rs`；数值子集含算术/比较/布尔、?:、直接调用与自尾递归循环；`fib(30)` 456.56→5.49 ms（约 83×，VM vs C -O3，含进程启动；见 `bench/aot_results.json`）；子集外 `E0504`，JIT/全语言 AOT 未实现。
- **模块命名空间**：`use "path" as Ns;`（`as` 关键字）；限定值/构造器/类型名 `Ns.name`，可嵌套 `A.B.f`；`k0 fmt` 保留限定名，支持模式与 `type` 字段；命名空间别名冲突 `E0206`；普通扁平 `use` 保持兼容。
- 加载器改为 `raw module -> flatten/emit`：同一源文件只解析一次，按别名生成改名拷贝，命名空间内不泄露未限定名字。
- 新增命名空间集成测试（限定值/模式/类型、嵌套别名、扁平+别名、std 别名、冲突、fmt 幂等）；`cargo test` 55 项（24 单元、29 CLI、2 示例）；42 个错误码（新增 `E0504`）。
- 仍未做：私有导出标记、包管理/版本锁、真实 AI A/B、JIT 与全语言 AOT 实现。

## 0.3.0 — 2026-12-18

- **工程**：GitHub Actions 三平台 CI（fmt/clippy/test/release build/`k0 test`）与 `v*` tag release workflow（macOS aarch64/x86_64、Linux x86_64、Windows x86_64 tar.gz + SHA256SUMS）；`docs/RELEASING.md`；`.gitattributes` LF 规范化。
- **标准库**：内嵌 `std/map`（关联列表）、`std/path`、`std/option`、`std/result`，`std/json` 辅助；内建 `replace/startsWith/endsWith/contains/upper/lower/repeat/chr/ord`、`tryReadDir/tryMakeDir/tryRemoveFile/tryRemoveDir/tryCurrentDir/exists`、`jsonParse/jsonStringify`。`Json`/`JField` 预置 ADT；共 45 个内建函数。
- **模式匹配**：`when` 守卫、精确长度列表模式、arm 级 or 模式（解析展开）；穷尽检查忽略守卫 arm；字节码 v4 新增 `ListLenEq`/`GetIndex`。
- **测试与诊断**：`k0 test --json`（捕获 stdout/stderr 并附结构化错误）、`--filter`、`--max-steps`/`--max-depth`；VM 增加输出捕获 API；`k0 fmt` 仍丢注释；内建 did-you-mean 保留。
- **资源边界**：单源码 16 MiB、全部已加载源码 64 MiB、模块 1024 上限（E0301）；此前的 AST/解析/类型/导入深度限制保持。
- **路线文档**：[`docs/ENGINE.md`](docs/ENGINE.md) 评估 AOT→C、JIT 的成本/风险与分阶段验收（0.3 未实现 JIT/AOT，推荐先做纯数值 AOT→C 原型）。[`bench/ai_eval.py`](bench/ai_eval.py) 提供多模型修复轮次 harness 与 mock 冒烟；未取得真实模型 A/B 数据。
- **未完成**：模块命名空间/私有导出、包管理、多错误恢复、浮点/record/rest 列表模式/完整嵌套穷尽、真实 LLM A/B、JIT/AOT 实现、并发/隔离/LSP。
- **验证**：`cargo test` 53 项（24 单元、27 CLI、2 示例）；clippy `-D warnings`、fmt check 通过；`k0 test tests/` 2 passed；`cargo test` 曾在 Windows CI 暴露 `.out` CRLF 问题并由 `.gitattributes` 修复。

## 0.2.0 — 2026-12-18

- 多文件模块 `use "path";` 与内嵌 `std/list`、`std/str`、`std/test`；跨文件诊断与多源码 `.k0c`。
- 泛型名义 ADT、`match` 模式匹配、预置 `Option(a)` / `Result(a,e)`、保守穷尽检查 `E0213` 与运行期 `E0414`。
- 可恢复错误内建 `tryToInt`、`tryReadFile`、`tryWriteFile`、`get`、`eprint`、`getEnv`。
- `k0 test` 文件级测试运行器与 `std/test` 断言。
- 字节码 v3（源码列表、构造器表、`TestCtor`/`GetField`/`MatchFail`），41 个登记错误码。
- VM 常数因子优化（`b190f25`）：六个负载 1.14–1.31×；文档与基准在 `bench/`。
- 49 项测试、clippy `-D warnings` 与 fmt 检查通过；独立审查修复了递归占位符泛化漏洞与深层 ADT 栈溢出。

## 0.1.0 — 2026-12-18

- 首个公开版本：表达式语言、HM 类型推断、字节码 VM、`k0 run/eval/check/types/fmt/compile/dis/spec/explain`。
- 7 个 token/运行基准、7 个示例、44 项测试；公开仓库与玩票声明。
