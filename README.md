# K0

面向 AI 的最小编程语言与工具链。目标不是让人读得舒服，而是让模型**少写 token、写错能被静态检查拦住、失败可复现**。

> **玩票项目声明**：K0 是一个出于兴趣做的实验项目，不是生产级、经过审计或带支持承诺的软件。语法、字节码和工具行为会随版本变化，不提供稳定性或安全性保证。后续版本补齐的“生产基本可用”特性不改变这个性质；不要把它用于关键业务或不受信任的代码。

```k0
fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(25)
```

`k0` 是单个约 506 KiB 的 macOS ARM64 原生可执行文件，包含词法器、解析器、Hindley–Milner 类型推断、字节码编译器、VM、规范格式化器、反汇编器和完整语言规范。无第三方依赖。

## 现在就能用

```sh
k0 eval 'fib(n)=n<2?n:fib(n-1)+fib(n-2);print(fib(25))'   # 75025
k0 run examples/fizzbuzz.k0
k0 spec            # 95 行，把整门语言塞进模型上下文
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
| 语法 | 全表达式；无缩进、无换行规则；`;` 分隔顶层条目；`c?a:b` 代替 `if/then/else`；`\x.e` 匿名函数 | 删除 `def`、`return`、花括号、关键字 `if/then/else` |
| 类型 | HM 全推断，`let` 多态；无类型标注语法 | 不用写类型，但类型错误在运行前报出 |
| 函数 | 多参数、非柯里化；尾调用复用栈帧 | 没有默认参数/可变参数/自动偏应用；用 lambda 显式返回函数 |
| 可变性 | 值全部不可变，闭包按值捕获；副作用只走内置函数 | 没有赋值、引用、可变数组、共享状态 |
| 数值 | 只有 `Int`（有符号 64 位）；溢出、除零是运行时错误 | 删除浮点、隐式转换和 wrapping 语义 |
| 格式 | `k0 fmt` 输出唯一规范形式：一行，除词法必需外无空格 | 同一 AST 只有一种写法，便于 diff、哈希、重写 |
| 运行 | 自己定义的字节码 + 栈式 VM；确定性步数预算和调用深度预算 | 不依赖宿主语言语义；死循环变成稳定错误码 `E0403` |
| 错误 | 稳定错误码、字节偏移、行列号、调用栈；`--json` 输出到 stdout | 模型和工具可直接分支处理；`k0 explain E040x` 查看解释 |
| 产物 | `.k0c` 自包含字节码（含源码、常量、原型、调试位置），可直接运行 | 编译与执行可分离；加载时校验每个索引、跳转和位置 |
| 面向模型 | `k0 spec [--json]` 就是完整手册；`k0 types` 给出推断后的签名 | 不用把仓库文档整篇塞进上下文 |

**AI-first 是设计取向，不是模型准确率结论。** 已实测的是 token 数、输出一致性、静态拒绝和 VM 边界；没有做 LLM 生成成功率对照。

## 语言速览

完整 EBNF、优先级、内置函数签名和错误码见 [`docs/SPEC.md`](docs/SPEC.md)；`k0 spec` 是同一份内容的英文紧凑版。

```k0
# 每个顶层条目是 name=expr 或 name(params)=expr；换行只是空白
twice(f)=\x.f(f(x));
compose(f,g)=\x.f(g(x));

# 顶层定义按顺序可见，可引用自己；后面的定义前面看不到
sum(n,acc)=n==0?acc:sum(n-1,acc+n);

# 块：从左到右求值，丢掉前面的值，返回最后一个
stats(s)=let ls=filter(\x.slen(x)>0,split(s,"\n"));(print(len(ls));print(fold(\a,x.a+len(split(x," ")),0,ls)));
stats(readAll())
```

`let x=v;e` 的 `e` **只是一个表达式**，它的作用域到下一个顶层 `;` 为止。要连续做多步，用块把后续包起来：

```k0
let x=readAll();(print(slen(x));print(x);x)
```

容易踩的规则：

- 换行不是分隔符；顶层条目用 `;`，`(a;b;c)` 是块。
- `let` 不递归；只有顶层定义可自递归。后面的顶层定义不可见。
- 多参数函数不自动柯里化：`f(a,b)` 对；`f(a)(b)` 要求 `f(a)` 本身返回函数。
- 没有浮点、字符类型、结构体、枚举、模式匹配、模块/包、异常捕获；运行时错误直接终止进程。
- 语法树深度上限 256；解析器递归计数上限 256（约 128 层括号嵌套）；推断类型深度上限 1024。超限是 `E0301`，不会栈溢出。

## 工具

| 命令 | 作用 |
|---|---|
| `k0 run <file.k0\|file.k0c> [-- args...]` | 编译并运行源码，或直接执行字节码。非 `()` 的最终结果按 K0 字面形式打印 |
| `k0 eval <source> [-- args...]` | 免文件运行一段源码 |
| `k0 check [--json] <file.k0>` | 只做语法/类型检查；成功输出 `ok` 或 JSON |
| `k0 types <file.k0>` | 输出每个顶层定义推断后的类型与结果类型 |
| `k0 fmt [-w] <file.k0>` | 输出/写回规范形式（幂等） |
| `k0 compile [-o out.k0c] <file.k0>` | 生成自包含字节码；默认把扩展名换成 `.k0c` |
| `k0 dis <file.k0\|file.k0c>` | 反汇编，附带常量、全局名与指令源码位置 |
| `k0 spec [--json]` | 完整语言手册 / 机读规范 |
| `k0 explain [CODE]` | 解释错误码；不带参数列出全部 |

`--json` 诊断写 stdout；人类可读诊断写 stderr。退出码：`0` 成功，`1` 运行期错误，`2` 语法/类型/编译/加载/CLI/I/O 错误。`run`/`check` 的 `--json` 连文件读取失败也输出 `E0411` JSON；CLI 用法错误仍是 stderr 文本。`run`/`eval` 的 `--max-steps N`（默认 100,000,000）和 `--max-depth N`（默认 10,000 帧）可调；`--json` 在 `run`/`eval` 中只改变错误格式，成功结果不变。`check --json` 成功时返回 `{"ok":true,"defs":[...],"result":"..."}`。命令行实参必须是合法 UTF-8（否则退出 2）；stdout 被提前关闭时，`print`/最终结果写出报 `E0411` 退出 1，`spec`/`dis` 等信息输出忽略写错误。

## 实测

7 个任务，K0 规范形式 vs 同输出 Python 源码；用真实分词器计数，完整逐题数据在 [`bench/RESULTS.md`](bench/RESULTS.md)（原始 JSON：[`bench/results.json`](bench/results.json)）。

| 分词器 | K0 | Python | 相对 Python | Python 去空行/注释并 `ast.unparse` 后 |
|---|---:|---:|---:|---:|
| DeepSeek-V3 | **326** | 410 | −20.5% | 408 → −20.1% |
| `o200k_base` | **310** | 402 | −22.9% | 402 → −22.9% |
| `cl100k_base` | **307** | 401 | −23.4% | 402 → −23.6% |

字符数 K0 为 721，Python 为 1,129（−36.1%）。K0 源码经 `k0 fmt` 规范化，且每个任务先验证 K0、Python、Python `ast.unparse` 版本 stdout 逐字节一致后才计数；K0 也显式写 `print`，没有利用顶层结果自动打印去拉低数字。因此这是保守口径。

执行速度不是目标：简单栈式 VM 在 CPU 重的任务上比 CPython 慢（`fib(30)` 623 ms vs 71 ms），但二进制启动更快（几个小任务约 3.2 ms vs 14.5 ms；7 次中位数，含进程启动）。见 [`bench/RESULTS.md`](bench/RESULTS.md)。

## 验证状态

- `cargo test`：44 项通过（22 单元、20 CLI 集成、2 示例）。包括 2,500 个随机 AST 的格式化↔解析往返、字节码 `.k0c` 往返执行、对序列化字节逐字节异或扰动不 panic、结构损坏模块的校验、全部 32 个错误码的登记与触发、深层嵌套/类型深度诊断、非 UTF-8 实参与断管道的非 panic 处理。
- `cargo clippy --all-targets -- -D warnings`：零告警。
- 7 个示例从源码和 `.k0c` 两条路径运行，输出与独立预期一致；源码均为 `k0 fmt` 规范形式。
- 反例：类型错误、越界、除零、溢出、尾调用深度、步数预算、函数比较、函数打印、未初始化全局、损坏字节码都有稳定错误码与测试。

## 目录

```text
src/            语言实现（lexer/parser/types/compiler/bytecode/vm/format/spec/main）
tests/          单元、CLI 集成、示例测试
examples/       7 个可执行示例与期望输出/.in
bench/          K0 与 Python 等价任务、token 对比、运行时对比、结果 JSON
docs/SPEC.md    语言规范（中文）
docs/DESIGN.md  取舍、实现结构、已知限制
```

## 明确没做

这是 v0.1，单文件程序：没有模块系统/包管理、浮点、结构体、枚举、模式匹配、可变状态、异常捕获、并发、JIT 或原生 AOT；VM 的列表长度上限固定 1,000,000，嵌套上限见上。没有用真实 LLM 跑生成准确率 A/B；也没有把 K0 生成与执行接入 agent 循环。这些不影响上面已经实测的 token、类型、字节码与运行边界结论。

MIT。见 [`LICENSE`](LICENSE)。
