# K0

面向 AI 的最小编程语言与工具链。目标不是让人读得舒服，而是让模型**少写 token、写错能被静态检查拦住、失败可复现**。

> **玩票项目声明**：K0 是一个出于兴趣做的实验项目，不是生产级、经过审计或带支持承诺的软件。语法、字节码和工具行为会随版本变化，不提供稳定性或安全性保证。0.2 补齐了模块、代数数据类型、错误处理与测试运行器等“生产基本可用”的基础，但不改变这个性质；不要把它用于关键业务或不受信任的代码。

```k0
fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(25)
```

`k0` 是单个约 587 KiB 的 macOS ARM64 原生可执行文件，包含词法器、解析器、Hindley–Milner 类型推断、ADT 与模式匹配、模块加载器、字节码编译器、VM、规范格式化器、反汇编器、测试运行器和完整语言规范。无第三方依赖。

## 现在就能用

```sh
k0 eval 'fib(n)=n<2?n:fib(n-1)+fib(n-2);print(fib(25))'   # 75025
k0 run examples/adt.k0                                   # 33 / 42 / missing
k0 run examples/modules.k0                               # 导入本地模块与内嵌 std/list
k0 eval 'use "std/list.k0";sortInts([5,1,4])'            # [1, 4, 5]
k0 test tests/                                          # 运行 .k0 文件并汇总 ok/FAIL
k0 spec            # 116 行，把整门语言塞进模型上下文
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
| 数据 | 值全部不可变；ADT + 模式匹配；内建 `Option(a)` 与 `Result(a,e)`；预置 `std/list`、`std/str`、`std/test` | 没有 record/结构体、可变数组、异常抛出式 `try`；可恢复失败用 `Option`/`Result` |
| 数值 | 只有 `Int`（有符号 64 位）；溢出、除零是运行时错误 | 删除浮点、隐式转换和 wrapping 语义 |
| 模块 | 顶层 `use "path";`；相对导入者文件解析，`std/...` 解析到内嵌模块；所有名字扁平化、按规范路径去重、检测循环 | 没有包管理器、版本依赖、命名空间或多模块私有导出；导入会共享同一全局命名空间 |
| 格式 | `k0 fmt` 输出唯一规范形式：一行，除词法必需外无空格 | 同一 AST 只有一种写法，便于 diff、哈希、重写 |
| 运行 | 自有字节码 + 栈式 VM；确定性步数预算和调用深度预算；0.2 优化调用与高阶回调分配 | 不依赖宿主语言语义；死循环变成稳定错误码 `E0403`；吞吐量仍不是强项 |
| 错误 | 41 个稳定错误码、字节偏移、行列号、调用栈；跨文件位置；`--json` 输出到 stdout | 模型和工具可直接分支处理；`k0 explain E040x` 查看解释 |
| 产物 | `.k0c` 自包含字节码（v3：全部源码、常量、原型、构造器表、调试位置） | 编译与执行可分离；编译后无需原导入文件；加载时校验索引、跳转和位置 |
| 面向模型 | `k0 spec [--json]` 就是完整手册；`k0 types` 给出推断后的签名 | 不用把仓库文档整篇塞进上下文 |

**AI-first 是设计取向，不是模型准确率结论。** 已实测的是 token 数、输出一致性、静态拒绝和 VM 边界；没有做 LLM 生成成功率对照。

## 0.2 的“生产基本可用”基础

这一版在原有语言核心上补齐了可用工具链需要的基础，但仍是一个玩票项目：

- **模块与内嵌标准库**：`use "path";` 可按文件路径导入（可省略 `.k0` 后缀），相对当前导入文件解析；`std/list`、`std/str`、`std/test` 嵌入二进制，不依赖工作区文件。重复导入去重，循环导入 `E0602`，缺失模块 `E0601`，嵌套超过 64 层 `E0603`，未知 `std/` 模块 `E0604`。所有导入扁平化，没有命名空间；跨模块重名是 `E0206`。
- **代数数据类型与模式匹配**：支持名义泛型 ADT、递归类型和构造器，`match` 可匹配构造器、嵌套模式、整数/布尔/字符串/Unit 字面量、变量绑定与 `_`。内建预置 `Option(a)=Some(a)|None` 与 `Result(a,e)=Ok(a)|Err(e)`；`type` 声明的字段类型会做类型参数与已知类型检查（`E0210`/`E0211`）。匹配做保守穷尽检查（`E0213`：变量/`_` 兜底，或覆盖全部构造器 / `true`+`false` / `()`）；嵌套的可失败模式仍可能在运行时落到 `E0414`。
- **可恢复失败**：新增 `tryToInt : Str -> Result(Int, Str)`、`tryReadFile : Str -> Result(Str, Str)`、`tryWriteFile : (Str, Str) -> Result((), Str)`、`get : ([a], Int) -> Option(a)`；原有的 `toInt`/`readFile`/`writeFile` 仍会在失败时以错误码终止。另有 `eprint`（stderr 输出）与 `getEnv : Str -> Option(Str)`。
- **测试运行器**：`k0 test <FILE_OR_DIR>...` 运行指定文件，目录会递归发现全部 `.k0`；每个文件独立编译执行，打印 `ok   path` / `FAIL path` 与汇总，任一失败退出 1。`std/test` 提供 `assert(cond,msg)` 与 `assertEq(actual,expected,msg)`；断言失败带调用栈。`k0 test` 目前没有 `--json`、过滤表达式或并发执行。
- **跨文件诊断**：解析/类型/运行期错误会带导入文件路径与局部行列号（文本 `--> file:line:col`，JSON 增加 `"file"` 字段，trace 同样带文件）。错误码登记表、`k0 explain` 与 `k0 spec` 同步更新到 41 个码。
- **工程化与证据**：`cargo fmt` 与 `cargo clippy --all-targets -- -D warnings` 零告警；49 项测试覆盖模块、ADT、错误处理、测试运行器、字节码 v3 序列化和损坏字节拒绝；性能与 token 数据可复现（见下文与 [`bench/OPTIMIZATION.md`](bench/OPTIMIZATION.md)）。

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
- 导入没有命名空间：直接使用导入模块的顶层名字；`use "std/list.k0";` 后可调用 `sortInts` 等。导入项总是先于当前模块的定义被展开；同一文件被不同路径重复导入只计一次。
- `match` 的分支按顺序尝试；`Some(x)` 是构造器模式，`x` 是绑定；普通标识符模式总是绑定，所以最后常用 `_ => ...` 兜底。不支持列表模式、or 模式、守卫和模式中的 `@`。
- 顶层值、内置函数和构造器共用一个命名空间，不能互相重名（`E0206`）；类型名单独一个命名空间，不能与内置类型或预置类型重名。
- 只有 `Int`，没有浮点/字符类型/record/结构体/异常捕获/并发/宏/FFI。运行时错误直接终止当前进程，除 `try*` 返回的 `Result` 外没有异常恢复。
- 字符串与列表不可变；字符串操作只受可用内存限制（`readAll`、`++`、`join` 等），列表长度上限 1,000,000，调用帧与步数预算见 `k0 spec`。语法树深度上限 256；解析器递归计数上限 256；推断类型深度上限 1024；导入嵌套上限 64；超限是 `E0301`/`E0603`。
- `k0 fmt` 基于 AST，**注释不保留**；`k0 fmt -w` 会覆盖文件。格式化前请备份或使用版本控制；`k0 fmt` 只解析当前文件，不检查导入是否可加载。

## 工具

| 命令 | 作用 |
|---|---|
| `k0 run <file.k0\|file.k0c> [-- args...]` | 编译并运行源码（及导入），或直接执行字节码。非 `()` 的最终结果按 K0 字面形式打印 |
| `k0 eval <source> [-- args...]` | 免文件运行一段源码 |
| `k0 check [--json] <file.k0>` | 只做语法/类型检查；成功输出 `ok` 或 JSON |
| `k0 types <file.k0>` | 输出每个顶层定义推断后的类型与结果类型 |
| `k0 test <file-or-dir>...` | 编译并运行测试文件（目录递归）；`ok`/`FAIL` 逐文件报告，失败退出 1 |
| `k0 fmt [-w] <file.k0>` | 输出/写回规范形式（幂等）；只解析当前文件，保留 `use` 项，不加载依赖 |
| `k0 compile [-o out.k0c] <file.k0>` | 生成自包含字节码；默认把扩展名换成 `.k0c`；包含所有导入源码 |
| `k0 dis <file.k0\|file.k0c>` | 反汇编，附带常量、全局名、构造器表与指令源码位置 |
| `k0 spec [--json]` | 完整语言手册 / 机读规范 |
| `k0 explain [CODE]` | 解释错误码；不带参数列出全部 |

`--json` 诊断写 stdout；人类可读诊断写 stderr。退出码：`0` 成功，`1` 运行期错误（含测试失败），`2` 语法/类型/编译/加载/CLI/I/O 错误。`run`/`check` 的 `--json` 连文件读取失败也输出 `E0411` JSON；CLI 用法错误仍是 stderr 文本。`run`/`eval` 的 `--max-steps N`（默认 100,000,000）和 `--max-depth N`（默认 10,000 帧）可调；`--json` 在 `run`/`eval` 中只改变错误格式，成功结果不变。`check --json` 成功时返回 `{"ok":true,"defs":[...],"result":"..."}`。命令行实参必须是合法 UTF-8（否则退出 2）；stdout 被提前关闭时，`print`/最终结果写出报 `E0411` 退出 1，`spec`/`dis` 等信息输出忽略写错误。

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

- `cargo test`：49 项通过（22 单元、25 CLI 集成、2 示例测试）。覆盖随机 AST 的格式化↔解析往返、字节码往返与对序列化字节逐字节异或扰动的非 panic 校验、模块导入/去重/循环/深度/跨文件诊断、ADT 与模式匹配、保守穷尽检查、全部 41 个错误码的登记与触发、容错内建与 `eprint`/`getEnv`、测试运行器、深层嵌套/类型深度诊断、非 UTF-8 实参与断管道的非 panic 处理。
- `cargo clippy --all-targets -- -D warnings`：零告警。
- `examples/` 10 个示例从源码和 `.k0c` 两条路径运行，输出与独立预期一致；源码均为 `k0 fmt` 规范形式（其中 `modlib.k0` 是 `modules.k0` 的导入目标）。
- 反例：类型错误、越界、除零、溢出、尾调用深度、步数预算、函数比较、函数打印、未初始化全局、损坏字节码、模块循环/缺失、非穷尽和非匹配模式都有稳定错误码与测试。
- 性能测试（`bench/perf_compare.py`, `bench/runtime_compare.py`）与 token 计数（`bench/token_compare.py`）的原始 JSON 和口径都提交在 `bench/`。

## 目录

```text
src/            语言实现（lexer/parser/adt/types/compiler/bytecode/vm/format/modules/spec/main）
stdlib/         内嵌标准库源码（list/str/test）
tests/          单元、CLI 集成、示例测试
examples/       10 个可执行示例与期望输出/.in（含模块与 ADT 示例）
bench/          token、运行时、优化前后对比、脚本与原始 JSON
docs/SPEC.md    语言规范（中文）
docs/DESIGN.md  取舍、实现结构、已知限制
```

## 仍然不做 / 边界

这是 0.2，仍是玩票项目：没有包管理器/版本解析/命名空间与私有导出，没有浮点、record/结构体、列表/or 模式、模式守卫、异常捕获、可变状态、并发、JIT 或原生 AOT；`k0 test` 没有 JSON/过滤/并发。ADT 匹配的穷尽检查是保守的，嵌套可失败模式可能留到运行时 `E0414`。字符串操作与 `readAll`/`++` 不在硬内存上限内，VM 的列表长度上限固定 1,000,000。没有用真实 LLM 跑生成准确率 A/B；也没有把 K0 生成与执行接入 agent 循环。这些不影响上面已实测的 token、类型、字节码、模块与运行边界结论。

MIT。见 [`LICENSE`](LICENSE)。
