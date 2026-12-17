# K0

面向 AI 的最小编程语言与工具链。目标不是让人读得舒服，而是让模型**少写 token、写错能被静态检查拦住、失败可复现**。

> **玩票项目声明**：K0 是一个出于兴趣做的实验项目，不是生产级、经过审计或带支持承诺的软件。语法、字节码和工具行为会随版本变化，不提供稳定性或安全性保证。0.3.1 在 0.2 的模块、ADT 与测试基础上补齐了工程化、JSON/目录 I/O、模式守卫/列表模式与测试报告，并评估了 JIT/AOT 路线，但不改变这个性质；不要把它用于关键业务或不受信任的代码。

```k0
fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(25)
```

`k0` 是单个约 700 KiB 的 macOS ARM64 原生可执行文件，包含词法器、解析器、Hindley–Milner 类型推断、ADT 与模式匹配、模块加载器、字节码编译器、VM、规范格式化器、反汇编器、测试运行器和完整语言规范。无第三方依赖。

## 现在就能用

```sh
k0 eval 'fib(n)=n<2?n:fib(n-1)+fib(n-2);print(fib(25))'   # 75025
k0 run examples/adt.k0                                   # 33 / 42 / missing
k0 run examples/modules.k0                               # 导入本地模块与内嵌 std/list
k0 eval 'use "std/list.k0";sortInts([5,1,4])'            # [1, 4, 5]
k0 test tests/                                          # 运行 .k0 文件并汇总 ok/FAIL
k0 test --json --filter smoke tests/                     # 机器可读报告 + 路径过滤
k0 spec            # 152 行，把整门语言塞进模型上下文
k0 spec --json     # 同一份规范的机读版
```

已安装到 `~/.cargo/bin/k0`。源码在 `/Users/cooper/Documents/Code/Personal/k0`，重新构建/安装：

```sh
cargo test
cargo build --release        # target/release/k0
cargo install --path . --force
```

需要 Rust 1.100+；本机验证版本 `rustc 1.100.1`，macOS 27.3 arm64。

## 设计取舍

| 取舍 | K0 的做法 | 省掉/得到什么 |
|---|---|---|
| 语法 | 全表达式；无缩进、无换行规则；`;` 分隔顶层条目；`c?a:b` 代替 `if/then/else`；`\x.e` 匿名函数；`type` / `match` 处理数据 | 删除 `def`、`return`、关键字 `if/then/else`；只有 ADT 需要 `type` 声明 |
| 类型 | HM 全推断，`let` 多态；无类型标注语法；`type Name(a,...)=Ctor(...)\|...` 名义泛型 ADT | 不用写值类型，但类型错误在运行前报出；构造器和模式匹配是类型安全的 |
| 函数 | 多参数、非柯里化；尾调用复用栈帧；构造器可作一等函数 | 没有默认参数/可变参数/自动偏应用；用 lambda 显式返回函数 |
| 数据 | 值全部不可变；ADT + 模式匹配（守卫、列表模式、arm 级 or 模式）；预置 Option/Result/Json；`std/list`、`std/str`、`std/test`、`std/map`、`std/path`、`std/option`、`std/result`、`std/json` | 没有 record/结构体、可变数组、异常抛出式 `try`；可恢复失败用 `Option`/`Result` |
| 数值 | 只有 `Int`（有符号 64 位）；溢出、除零是运行时错误 | 删除浮点、隐式转换和 wrapping 语义 |
| 模块 | 顶层 `use "path";` 扁平导入，或 `use "path" as Ns;` 限定命名空间（值/构造器/类型、嵌套别名）；相对导入者解析、内嵌 `std/...`、去重与循环检测 | 没有包管理器、版本锁或私有导出；命名空间会暴露目标模块所见全部名字 |
| 格式 | `k0 fmt` 输出唯一规范形式：一行，除词法必需外无空格 | 同一 AST 只有一种写法，便于 diff、哈希、重写 |
| 运行 | 默认字节码 VM（确定性步数/深度预算）；0.3.1 提供纯数值子集的实验性 AOT→C 原型（`k0 aot`，`E0504` 拒绝子集外代码）；JIT/完整 AOT 未实现 | 不依赖宿主语言语义；死循环变成稳定错误码 `E0403`；数值原型 `fib(30)` 实测约 83× VM，但不是全语言后端，路线见 [`docs/ENGINE.md`](docs/ENGINE.md) |
| 错误 | 42 个稳定错误码、字节偏移、行列号、调用栈；跨文件位置；`--json` 输出到 stdout | 模型和工具可直接分支处理；`k0 explain E040x` 查看解释 |
| 产物 | `.k0c` 自包含字节码（v4：全部源码、常量、原型、构造器表、调试位置） | 编译与执行可分离；编译后无需原导入文件；加载时校验索引、跳转和位置 |
| 面向模型 | `k0 spec [--json]` 就是完整手册；`k0 types` 给出推断后的签名 | 不用把仓库文档整篇塞进上下文 |

**AI-first 是设计取向，不是模型准确率结论。** 已实测的是 token 数、输出一致性、静态拒绝和 VM 边界；没有做 LLM 生成成功率对照。

## 0.3 的“生产基本可用”增量

0.3 在 0.2 基础上继续向可用工具链靠拢；仍是玩票项目，下面是实际交付：

- **模块命名空间**：新增 `use "path" as Ns;`（`as` 关键字），目标模块的顶层值/构造器/类型只通过 `Ns.name` 访问；可嵌套（`A.B.f`）、可用于模式与 `type` 字段，`k0 fmt` 保留限定名。普通 `use` 仍扁平兼容；没有私有导出/包管理，`as` 别名冲突（同作用域指向不同模块）报 `E0206`。
- **工程化与发布**：新增 `.github/workflows/ci.yml`（Ubuntu/macOS/Windows 的 clippy、test、release build、`k0 test`）和 `release.yml`（`v*` tag 构建 4 个目标包的 tar.gz + `SHA256SUMS`）；新增 `CHANGELOG.md`、[`docs/RELEASING.md`](docs/RELEASING.md) 与 `.gitattributes`（LF 规范化）。CI 已实际跑过三平台并修掉 Windows 换行符测试问题。
- **实用标准库与系统 I/O**：新增内嵌 `std/map`（O(n) 关联列表）、`std/path`、`std/option`、`std/result`、`std/json`；内建 `replace`、`startsWith`、`endsWith`、`contains`、`upper`、`lower`、`repeat`、`chr`、`ord`、`tryReadDir`、`tryMakeDir`、`tryRemoveFile`、`tryRemoveDir`、`tryCurrentDir`、`exists`、`jsonParse`、`jsonStringify`（共 45 个内建）。`Json`/`JField` 是预置 ADT；JSON 严格 i64、支持转义/代理对，嵌套上限 256。
- **模式匹配增强**：`pattern when guard => body` 守卫（模式绑定后求值，必须为 Bool，失败落到下一 arm，不计入穷尽）；`[p1,...,pn]` 精确长度列表模式；arm 级 `p1 | p2 => body` 在解析时展开为多 arm（`k0 fmt` 输出展开形式）。嵌套列表中的 or 模式、rest/cons 列表模式仍不支持。
- **测试 / VM 输出捕获**：`k0 test` 支持 `--json`（捕获每个用例 stdout/stderr，报告结构化错误）、`--filter SUBSTR`、`--max-steps N`、`--max-depth N`。`k0 test` 仍无并发/单函数自动发现/文件级墙钟超时。
- **资源与诊断**：加载器加入单源 16 MiB、全部源码 64 MiB、模块数 1024 的硬上限（复用 `E0301`）；`k0 test --json` 复用 `diag_error_json`；0.2 已有的 did-you-mean 建议保留。全量诊断仍只报首个错误、没有多错误恢复。
- **AI-first / 引擎路线**：新增 [`bench/ai_eval.py`](bench/ai_eval.py)（OpenAI-compatible 多模型、多任务、修复轮次、token 统计的 harness；`--mock`/`--dry-run` 已跑通，缺少 API key 未做真实模型 A/B）；[`docs/ENGINE.md`](docs/ENGINE.md) 给出 AOT→C 优先于 JIT 的评估与验收门槛；0.3.1 已实现 **纯数值子集 AOT→C 原型**：[`k0 aot`](src/aot.rs) 接受顶层数值函数、Int/Bool 运算/比较/?:/直接调用与自尾递归循环，子集外（列表/字符串/ADT/match/let/闭包/内建/带点限定名等）报 `E0504`；扁平数值模块在加载后若只含子集函数也可接受，对其他函数的调用是普通 C 调用（仅自尾调用/尾位 &&、|| 降为循环）。实测 `fib(30)` VM 456.6 ms → AOT 5.5 ms（约 83×，含进程启动），尾递归求和 211.5→2.9 ms（约 72×）；emit/`cc -O3` 各约 50 ms，一次编译可复跑。JIT/全语言 AOT 仍未实现。
- **仍未做**：私有导出（命名空间已有，但 `use ... as` 仍暴露目标模块可见的全部名字）、包管理器/版本锁、多错误恢复、浮点/record/rest 列表模式/完整嵌套穷尽、真实 LLM A/B、JIT 与全语言 AOT 编译器、并发/隔离/编辑器 LSP。
- **验证数字**：`cargo test` 55 项（24 单元、29 CLI、2 示例）；`cargo clippy --all-targets -- -D warnings` 零告警；`k0 test tests/` 2 passed；示例 10 个从源码与 `.k0c` 两条路径通过。

## 语言速览

完整 EBNF、类型规则、内置函数签名和错误码见 [`docs/SPEC.md`](docs/SPEC.md)；`k0 spec` 是同一份内容的英文紧凑版。

```k0
# 顶层条目：name=expr / name(params)=expr / use / type
twice(f)=\x.f(f(x));
compose(f,g)=\x.f(g(x));

# 尾递归求和（求和 1..n）
sum(n,acc)=n==0?acc:sum(n-1,acc+n);

# 泛型 ADT + 嵌套模式匹配
type Tree(a)=Leaf(a)|Node(Tree(a),Tree(a));
sumTree(t)=match t{Leaf(n)=>n;Node(l,r)=>sumTree(l)+sumTree(r)};

# Option/Result 做可恢复失败
describe(s)=match tryToInt(s){Ok(n)=>"int "++show(n);Err(e)=>e};
[sumTree(Node(Leaf(1),Leaf(2))),describe("42"),describe("x")]
```

`let x=v;e` 的 `e` **只是一个表达式**；要连续做多步用块包起来：

```k0
let x=readAll();(print(slen(x));print(x);x)
```

容易踩的规则：

- 换行不是分隔符；顶层条目、`let` 值与 `match` 分支用 `;` 分隔（`match` 末尾可省一个 `;`）。`(a;b;c)` 是块。
- `let` 不递归；只有顶层定义可自递归。后面的顶层定义不可见（除非通过之前 `use` 导入）。
- 多参数函数不自动柯里化；`f(a,b)` 对；`f(a)(b)` 要求 `f(a)` 返回函数。
- 导入默认扁平：`use "std/list.k0";` 后可直接调用 `sortInts` 等；`use "lib.k0" as L;` 后用 `L.foo`、模式 `L.Ctor` 与类型 `L.Type`；可嵌套 `A.B.f`。命名空间导入不提供未限定名字。导入项总是先于当前模块的定义被展开；同一文件被不同路径重复导入只计一次（命名空间副本按别名生成）。
- `match` 的分支按顺序尝试；`Some(x)` 是构造器模式，`x` 是绑定；普通标识符模式总是绑定，所以最后常用 `_ => ...` 兜底。支持 `when` 守卫、`[p1,...,pn]` 精确列表模式、arm 级 `p1 | p2`（解析器展开）；不支持 rest/cons 列表模式、嵌套 or 模式、`@` 别名。守卫为 false 的 arm 不计入穷尽，静态穷尽检查（`E0213`）对嵌套可失败模式仍是保守的，可能运行时 `E0414`。
- 顶层值、内置函数和构造器共用一个命名空间，不能互相重名（`E0206`）；类型名单独一个命名空间，不能与内置类型或预置类型重名。
- 只有 `Int`，没有浮点/字符类型/record/结构体/异常捕获/并发/宏/FFI。运行时错误直接终止当前进程，除 `try*` 返回的 `Result` 外没有异常恢复。
- 字符串与列表不可变；字符串操作只受可用内存限制（`readAll`、`++`、`join`、`replace` 等），列表长度上限 1,000,000，调用帧与步数预算见 `k0 spec`。输入硬上限：AST 深度 256、解析递归 256、类型深度 1024、导入嵌套 64、单文件 16 MiB、全部源码 64 MiB、模块 1024；超限是 `E0301`/`E0603`。
- `k0 fmt` 基于 AST，**注释不保留**；`k0 fmt -w` 会覆盖文件。格式化前请备份或使用版本控制；`k0 fmt` 只解析当前文件，不检查导入是否可加载。

## 工具

| 命令 | 作用 |
|---|---|
| `k0 run <file.k0\|file.k0c> [-- args...]` | 编译并运行源码（及导入），或直接执行字节码。非 `()` 的最终结果按 K0 字面形式打印 |
| `k0 eval <source> [-- args...]` | 免文件运行一段源码 |
| `k0 check [--json] <file.k0>` | 只做语法/类型检查；成功输出 `ok` 或 JSON |
| `k0 types <file.k0>` | 输出每个顶层定义推断后的类型与结果类型 |
| `k0 test [--json] [--filter SUBSTR] [--max-steps N] [--max-depth N] <file-or-dir>...` | 编译并运行测试文件（目录递归）；`ok`/`FAIL` 逐文件报告，失败退出 1；JSON 模式捕获输出并附错误对象 |
| `k0 fmt [-w] <file.k0>` | 输出/写回规范形式（幂等）；只解析当前文件，保留 `use` 项，不加载依赖 |
| `k0 compile [-o out.k0c] <file.k0>` | 生成自包含字节码；默认把扩展名换成 `.k0c`；包含所有导入源码 |
| `k0 aot [-o out.c] <file.k0>` | **实验性纯数值子集** AOT→C 原型；默认输出 `.c`，需宿主 `cc` 编译；子集外报 `E0504` |
| `k0 dis <file.k0\|file.k0c>` | 反汇编，附带常量、全局名、构造器表与指令源码位置 |
| `k0 spec [--json]` | 完整语言手册 / 机读规范 |
| `k0 explain [CODE]` | 解释错误码；不带参数列出全部 |

`--json` 诊断写 stdout；人类可读诊断写 stderr。退出码：`0` 成功，`1` 运行期错误（含测试失败），`2` 语法/类型/编译/加载/CLI/I/O 错误。`k0 test` 内部用例出错时按测试失败计 1；只有 CLI/路径/无匹配文件才返回 2。`run`/`check` 的 `--json` 连文件读取失败也输出 `E0411` JSON；CLI 用法错误仍是 stderr 文本。`run`/`eval` 的 `--max-steps N`（默认 100,000,000）和 `--max-depth N`（默认 10,000 帧）可调；`--json` 在 `run`/`eval` 中只改变错误格式，成功结果不变。`check --json` 成功时返回 `{"ok":true,"defs":[...],"result":"..."}`。命令行实参必须是合法 UTF-8（否则退出 2）；stdout 被提前关闭时，`print`/最终结果写出报 `E0411` 退出 1，`spec`/`dis` 等信息输出忽略写错误。

## 实测

7 个 token 任务，K0 规范形式 vs 同输出 Python 源码；用真实分词器计数，完整逐题数据在 [`bench/RESULTS.md`](bench/RESULTS.md)（原始 JSON：[`bench/results.json`](bench/results.json)）。

| 分词器 | K0 | Python | 相对 Python | Python 去空行/注释并 `ast.unparse` 后 |
|---|---:|---:|---:|---:|
| DeepSeek-V3 | **326** | 410 | −20.5% | 408 → −20.1% |
| `o200k_base` | **310** | 402 | −22.9% | 402 → −22.9% |
| `cl100k_base` | **307** | 401 | −23.4% | 402 → −23.6% |

字符数 K0 为 721，Python 为 1,129（−36.1%）。K0 源码经 `k0 fmt` 规范化，且每个任务先验证 K0、Python、Python `ast.unparse` 版本 stdout 逐字节一致后才计数；K0 也显式写 `print`，没有利用顶层结果自动打印去拉低数字。因此这是保守口径；没有做 LLM 生成准确率 A/B，也没有测模块/ADT 语法在更多任务上的平均 token 优势。

执行速度不是主要目标：简单栈式 VM 在 CPU 重的任务上仍比 CPython 慢（0.2.0 本机 `fib(30)` 487 ms vs 67 ms；尾递归求和 1,000,000 项 227 ms vs 44 ms），但二进制启动更快（几个小任务约 3–4 ms vs 14 ms；7 次中位数，含进程启动）。见 [`bench/RESULTS.md`](bench/RESULTS.md)。

0.2 已做一轮 VM 常数因子优化（`b190f25`，六个负载相对首版 release 为 1.14–1.31×）：`fib(30)` 约 603→489 ms（1.23×），尾递归求和 258→227 ms（1.14×），`map`+`filter` 回调负载 97→79 ms（1.23×），闭包调用循环 71→54 ms（1.31×）。这是复用调用帧与实参槽、共享闭包原型、避免高阶回调临时 `Vec` 的结果，不是 JIT。测量方法、基线提交、复现脚本和完整表见 [`bench/OPTIMIZATION.md`](bench/OPTIMIZATION.md) 与 [`bench/perf_results.json`](bench/perf_results.json)。

## 验证状态

- `cargo test`：55 项通过（24 单元、29 CLI 集成、2 示例测试）。覆盖随机 AST 的格式化↔解析往返、字节码往返与非 panic 校验、模块导入/去重/循环/深度/跨文件诊断、ADT 与模式匹配（守卫、列表模式、arm or）、保守穷尽检查、全部 42 个错误码的登记与触发、容错/字符串/目录/JSON 内建、标准库、测试运行器 JSON/过滤/预算、深层嵌套与 CLI I/O 边界。
- `cargo clippy --all-targets -- -D warnings`：零告警。
- `examples/` 10 个示例从源码和 `.k0c` 两条路径运行，输出与独立预期一致；源码均为 `k0 fmt` 规范形式（其中 `modlib.k0` 是 `modules.k0` 的导入目标）。
- 反例：类型错误、越界、除零、溢出、尾调用深度、步数预算、函数比较、函数打印、未初始化全局、损坏字节码、模块循环/缺失、非穷尽和非匹配模式都有稳定错误码与测试。
- 性能测试（`bench/perf_compare.py`, `bench/runtime_compare.py`）、token 计数（`bench/token_compare.py`）与 AI harness mock（`bench/ai_eval_mock.json`）的原始 JSON/口径都提交在 `bench/`。
- API 层的 AI A/B 尚未运行：当前环境没有可用的模型 API 凭据，`bench/ai_eval.py --mock` 只验证了 harness，不代表模型成绩。JIT/AOT 只有 [`docs/ENGINE.md`](docs/ENGINE.md) 的可行性评估，没有性能原型数据。

## 目录

```text
src/            语言实现（lexer/parser/adt/types/compiler/bytecode/vm/format/modules/json/aot/spec/main）
stdlib/         内嵌标准库源码（list/str/test/map/path/option/result/json）
tests/          单元、CLI 集成、示例测试
examples/       10 个可执行示例与期望输出/.in（含模块与 ADT 示例）
bench/          token、运行时、优化前后、AOT 原型对比、AI harness 与原始 JSON
docs/SPEC.md    语言规范（中文）
docs/DESIGN.md  取舍、实现结构、已知限制
docs/ENGINE.md  JIT/AOT 可行性、门槛与分阶段路线
```

## 仍然不做 / 边界

这是 0.3.1，仍是玩票项目：没有包管理器/版本解析/私有导出（`use ... as` 命名空间已支持）；没有浮点、record/结构体、列表 rest/cons 模式、嵌套 or 模式、异常捕获、可变状态、并发、JIT 或全语言 AOT；`k0 test` 没有并发/单测自动发现/文件级墙钟超时。ADT 匹配的穷尽检查是保守的，嵌套可失败模式可能留到运行时 `E0414`。字符串操作与 `readAll`/`++` 不在硬内存上限内，VM 的列表长度上限固定 1,000,000。没有用真实 LLM 跑生成准确率 A/B；也没有把 K0 生成与执行接入 agent 循环。AOT 仅有纯数值子集原型，JIT/全语言 AOT 仍是路线评估，详见 [`docs/ENGINE.md`](docs/ENGINE.md)。这些不影响上面已实测的 token、类型、字节码、模块与运行边界结论。

MIT。见 [`LICENSE`](LICENSE)。
