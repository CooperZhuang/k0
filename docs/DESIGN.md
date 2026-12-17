# 设计记录

版本 0.3.1。规范见 [`SPEC.md`](SPEC.md)。JIT/AOT 路线见 [`ENGINE.md`](ENGINE.md)。这是一个玩票项目，下面记录的是当前实现的取舍，不是稳定性或安全承诺。

## 问题

让模型写程序时，成本主要来自三处：输出代码的 token、猜错语义后的往返、错误反馈是否可机械处理。K0 的假设是：一门为模型设计的语言应当把这三件事放在前面，而把人类习惯（可读性、缩进、关键字、生态）放在后面。

这是设计取向，不是已验证的模型准确率结论。已实测的是源码 token 数、同一任务输出一致性、静态拒绝、字节码与运行边界；没有跑 LLM 生成成功率对照。

## 约束

- 单机 macOS，原生可执行；不依赖网络、Python、Node。
- 编译器 + 运行时自包含，只有 std，无第三方 crate。
- 任何正常编译的源码程序都不能让 VM panic、越界读内存或无限执行（在给定预算内）；伪造字节码加载校验拒绝而不是 panic。
- 失败要带稳定错误码；同一份源码的编译结果可复现。
- 语言规范要小到一次上下文就能读完（0.2 的 `k0 spec` 为 116 行）。

## 选型

### 表达式语言 + 少量声明

核心仍是中缀算术 + 前缀特殊形式（`let`、lambda）+ 三元 `? :`。0.2 只增加了数据建模必需的两个声明式语法：顶层 `type Name(a,...) = Ctor(...) | ...` 和 `match e { pat => body; ... }`。没有增加 `if/then/else`、`return`、语句块或类型标注值语法；原有 `name=expr` / `name(p...)=expr` 与 `;` 规则保持不变。

### 静态 HM 推断 + 名义 ADT

HM 推断让调用方不写类型，同时把参数个数、分支不一致、列表混杂、构造器字段与模式类型不匹配、occurs check 等错误在运行前报出。ADT 是名义的（按类型名与类型参数区分），类型参数由构造器方案隐式量化：

- `Option(a) = Some(a) | None` 与 `Result(a,e) = Ok(a) | Err(e)` 是预置类型；
- 构造器是值：无字段时直接得到 ADT 值，有字段时是普通函数，可用于 `map(Some, xs)`；
- 字段类型在 `type` 声明处解析（`E0210`/`E0211`）；构造器方案随每次使用实例化，所以 `Some` 可以多态使用；
- 不支持类型类、子类型、GADT、存在类型、row polymorphism；`==` 与 `show` 仍能作用到任意类型，"可比较/可显示"不是类型级约束（函数/构造器值在运行时 E0407/E0408）。

名称空间：值（顶层定义、内置、构造器）共享一个；类型单独一个。顶层值/构造器/内置之间的冲突在类型检查前报 `E0206`；类型声明不能复用内置类型名或预置 Option/Result。

### 模式匹配

`match` 按顺序检查分支。编译器把 scrutinee 存入临时槽，然后为每个分支生成：

- 构造器：`TestCtor(id)`，失败则跳到下一分支；对每个字段 `GetField(i)` 到临时槽后递归匹配子模式；
- 字面量：读取槽、压常量、`Eq`，`JumpIfFalse`；
- 变量 / `_`：写入局部槽（变量绑定）或不生成检查。

分支体在新增的作用域里编译，成功之后 `Jump` 到结束；全部失败落到 `MatchFail`（运行时 `E0414`）。尾位置会沿分支体传递，因此 `match` 里的递归可以尾调用。

穷尽检查是保守的、只做顶层判断：出现变量模式（非构造器）或 `_` 就直接通过；否则 Bool 要求 `true` 与 `false` 都出现，Unit 要求 `()`，ADT 要求所有构造器都出现，其他类型要求通配。嵌套可失败模式（如只写 `Some(1)` 而漏掉其他整数）不会被静态证明；此时若没有兜底分支会在运行时得到 `E0414`。这是有意的简化，不是完整模式分析。

### 模块是加载期扁平化/命名空间化

`use "path";` 由 `modules.rs` 在解析每个文件后立即做深度优先加载：相对导入者文件解析，可省略 `.k0`；`std/...` 查内嵌字符串表；规范路径去重、活动栈检测循环（`E0602`）、嵌套上限 64（`E0603`）、未知标准模块 `E0604`、缺失或不可读 `E0601`。

每个文件的 AST span 会被整体平移到一个全局字节偏移空间，`Source` 保存多个 `SourceFile { name, text, base, line_starts }`；所有诊断、`span_end`、trace 与实际 JSON 文件字段都通过同一偏移表定位回原文件与局部行列号。加载器把导入项先于当前文件条目展开为一个 `Program`，`use` 本身在类型检查/编译前被移除。0.3.1 起普通 `use` 仍扁平展开，`use ... as Ns` 会按别名生成改名副本；类型检查、闭包捕获、字节码调试位置仍无需知道“模块”存在。仍没有私有导出；普通扁平导入重名仍是 `E0206`。`.k0c` 保存全部已加载文件，字节码运行不再读源码文件。

### 函数是多参数、非柯里化的

`f(x,y)` 是接受两个参数的调用；`f(x)(y)` 只有在 `f(x)` 返回函数时才合法。这样一次调用只创建一个帧，`fib` 不需要每层分配偏应用闭包，错误信息能直接说“期望 2 个参数得到 1 个”。尾调用在函数体最终位置以及三元分支、`let` body、块最后一项、`&&`/`||` 最后求值侧、`match` 分支传递。

## 实现结构

```text
lexer.rs    字节级扫描，span、注释、字符串转义、i64 范围检查；关键字 type/match/use
parser.rs   递归下降 + 优先级攀爬；type 声明、match、模式、块/三元/lambda/let；深度计数
ast.rs      带 span 的表达式、类型声明、模式、条目（Def/Expr/Use/Type）
modules.rs  use 解析、文件读取、std 表、去重/循环/深度、全局 span 平移与扁平化
adt.rs      预置 Option/Result、构造器表、ID 与 arity、重复/保留名检查
types.rs    HM：fresh/occurs/unify/generalize/instantiate；Ty::Adt；模式检查、构造器方案、保守穷尽
compiler.rs AST → FnProto：局部槽、捕获、upvalue、absolute jumps、尾调用、TestCtor/GetField/MatchFail
bytecode.rs v4 模块/源码列表/常量/原型/构造器表/全局/指令（含列表模式/守卫）；读取器边界检查、validate、dis
vm.rs       栈式 VM：帧、按值捕获闭包、尾调用复用帧、ADT 值/构造器调用、步数与深度、内置
format.rs    AST → 规范单行源码（含 use/type/match/模式）；quote_str
spec.rs      grammar/语义/内置文档/错误码注册表；文本与 JSON 两个版本
main.rs      手写参数解析与子命令（含 test 运行器）；统一文本/JSON 诊断
stdlib/      内嵌 K0 源码：list.k0、str.k0、test.k0
```

流水线：

```text
source → modules::load（解析每个文件 → span 平移 → 展开 use）
       → adt::collect → HM 推断（构造器/模式/穷尽）→ bytecode compile
       → validate → .k0c（可选，含全部源码与构造器表）→ VM
```

- **闭包**：编译期为每个自由变量记录捕获来源（父局部槽或父 upvalue），`MakeClosure` 前按顺序压栈。运行期闭包持有不可变的 `Rc<Vec<Value>>` 与 `Rc<FnProto>`；变量不可变，按值捕获无生命周期问题。
- **调用与帧**：`Closure` 的原型是 `Rc<FnProto>`，VM 缓存 `module.protos` 引用；`Call` 移除被调值后直接复用实参槽作为新帧局部槽，不分配每帧 `Vec`；`TailCall` 在栈上交换实参、截断并替换当前帧/指令指针；`run_frames_inner` 把当前帧放在局部变量，`frames` 只保存调用者。`map`/`filter`/`fold` 的闭包回调走 `apply_args<const N>`，直接从定长数组填栈。
- **ADT 运行时**：`ValueKind::Adt(Rc<AdtValue { ctor, fields }>)` 表示已构造值；`ValueKind::Ctor(u32)` 表示非空构造器函数。`Constant::Ctor(id)` 在 VM 里按 `module.ctors[id].arity` 决定得到值还是函数。`TestCtor`/`GetField`/`MatchFail` 是 0.2 新增指令；`show` 与 `==` 的结构遍历用显式工作栈；`AdtValue` 的自定义 `Drop` 用工作栈释放唯一嵌套容器（共享 Rc 只减计数），因此深层递归 ADT（如 20,000 层 `Nat`）不会耗尽 Rust 栈；普通 `Value` 与列表/闭包沿用默认析构路径。函数与未应用构造器不能比较/显示。`Module.ctors` 固定按预置 Option/Result/Json/JField 优先（Some/None/Ok/Err/JNull/JBool/JNum/JStr/JArr/JObj/JField，ID 0–10）、再源码顺序分配全局 tag；每个模块都带完整表。
- **可恢复错误**：`tryToInt`/`tryReadFile`/`tryWriteFile`/`get`/`getEnv` 返回预置 ADT 的 `Ok`/`Err` 或 `Some`/`None` 值；失败的 OS/解析信息放在 Err 字符串里。原有 `toInt`/`readFile`/`writeFile`/`error` 的终止语义保持不变；`eprint` 写 stderr 并报告 E0411。强制版本只提供这些原语，没有异常捕获。
- **运行时错误**：每条指令带 span；错误从内层 `run_frames_inner` 返回时逐层附上活动帧（最多 32 条，最内层在前）。`--json` 通过同一 `Source` 输出 `file/line/col/endLine/endCol`，trace 也带文件。
- **字节码 v4**：自包含，保存 `sources: Vec<(name,text)>`（按加载顺序拼接后的全局 span 空间）、constants、protos、ctors、globals、每指令 debug span。读取器使用带边界检查的切片，长度字段不直接预分配不可信内存；`validate` 检查所有索引/跳转/局部/捕获/原型/常量（含 `Ctor` id）、每函数 `Return` 结尾、locations 与 code 对齐。`deserialize_never_panics_on_mutated_bytes` 对每个字节异或后仍不 panic。
- **确定性**：源码编译得到的 `Module` 在重复编译时逐字节一致（`compile_is_deterministic`）；序列化固定顺序 little-endian；全局槽与构造器 ID 按源/加载顺序分配，不依赖 HashMap 迭代序。HashMap 只做查找。
- **嵌套边界**：parser 递归计数上限 256、AST 深度上限 256（迭代检查）、类型深度上限 1024、导入嵌套 64；超限 `E0301`/`E0603`。`deep`/`occurs` 等用引用跟随变量，避免嵌套类型平方复制。
- **测试运行器**：`k0 test` 在 CLI 层发现 `.k0` 文件（目录递归、排序、去重），对每个文件走同一条加载/类型检查/编译/VM 路径；文件相互独立，失败不阻止后续文件，最后汇总。测试文件通常 `use "std/test";` 并以返回 Unit 的断言结束。

## 安全边界

K0 **不是** OS 沙箱：`readFile`/`writeFile` 和 `tryReadFile`/`tryWriteFile` 可访问进程有权限的路径；`use "relative"` 可沿相对路径读取文件（`../` 合法），`use "/absolute"` 也可解析；`getEnv` 可读环境变量。没有 capability 隔离、地址空间限制或信号隔离。VM 运行期的确定性限制只有步数、调用帧数、高阶回调嵌套和列表长度；字符串大小（`++`、`join`、`readAll`、`readFile`）与模块/导入可读总量不在硬上限内。编译/类型检查另有结构性上限，但没有墙钟时间预算：超大的平铺程序或大量模块仍可能很慢。对不受信任输入请在外部设超时与大小上限；不要用它直接运行不受信任的第三方代码。它适合本地、可审查工具脚本和受控的模型输出。

正常类型良好源码的运行期失败都带错误码；手工构造的 `.k0c` 违反运行期不变量时报 `E0498`/`E0503` 而不是 panic（测试覆盖已覆盖的路径）。没有操作系统级信号/超时兜底；`--max-steps` 是确定性资源边界。测试运行器不把失败当作异常，只汇总退出码，不提供隔离——一个测试可读写文件。

## 与其它方向的比较

| 方案 | 省 token 的潜力 | 代价 / 为什么没选 |
|---|---|---|
| 超短栈式字节码文本 | 高 | 顺序/栈深浅容易错，错误码对模型不友好；未实测生成准确率 |
| S 表达式 | 中 | 括号 token 多，且可直接用 Lisp；差异化小 |
| 只输出 JSON AST | 低 | 结构冗长；不直接可执行 |
| Python 子集 | 中 | 仍有人类语法包袱，语义大（异常、可变性、浮点、隐式转换） |
| AOT 到原生 | 运行快 | 需要代码生成/链接/GC；当前优先语言边界和可验证性，先做自有字节码 VM |
| 完整包管理/私有导出 | 工程化 | 0.3.1 已有 `use ... as` 命名空间与路径去重；仍无版本锁/私有导出/增量编译 |

## 实测

- **Token**：7 个原任务，K0 规范形式对 Python 降低 20.5%（DeepSeek-V3）、22.9%（`o200k_base`）、23.4%（`cl100k_base`）。这是保守口径：K0 也显式 `print`，未利用顶层结果自动打印；Python 基线为正常写法，并另比 `ast.unparse` 去空行的规范化版本（−20.1% / −22.9% / −23.6%）。逐题数据见 [`../bench/RESULTS.md`](../bench/RESULTS.md)。
- **执行**：0.2.0 本机 `fib(30)` 约 487 ms（CPython 67 ms），尾递归求和 1,000,000 项约 227 ms（CPython 44 ms）；小任务约 3–4 ms（CPython 约 14 ms）。0.2 的常数因子优化相对首版在六个负载上为 1.14–1.31×；方法与数据见 [`../bench/OPTIMIZATION.md`](../bench/OPTIMIZATION.md)。
- **正确性**：55 项测试通过（24 单元、29 CLI 集成、2 示例），含随机 AST 的格式化/解析往返、`.k0c` 往返执行、逐字节异或扰动不 panic、全部 42 个错误码的触发与登记、10 个示例从源码和字节码两条路径执行、模块/ADT/错误处理/测试运行器回归、损坏字节码拒绝、嵌套/类型深度诊断与 CLI I/O 边界。`cargo clippy --all-targets -- -D warnings` 零告警。

## 已知限制与后续可做的事

- 模块已支持 `use "path" as Ns;` 限定命名空间（AST 加载期按别名生成改名副本，支持嵌套别名、构造器模式与限定类型名）；仍无私有导出、包管理器、版本锁/依赖解析，普通扁平导入跨模块同名仍是 E0206。
- 模式匹配已有守卫、精确长度列表模式与 arm 级 or（解析展开）；仍缺 rest/cons 列表模式、嵌套 or、完整嵌套穷尽分析；静态错误 `E0213` 只覆盖保守情形，运行时仍可能 E0414。
- 无浮点、record、异常捕获、并发、宏、FFI、JIT 或全语言 AOT；无编辑器/LSP 集成；`k0 test` 已有 JSON/过滤/确定性预算，但仍无并发隔离或墙钟超时；模块命名空间已有，私有导出/包管理仍缺。
- 没有实现“生产级”运维特性：没有信号/超时沙箱、没有内存配额（字符串/导入大小）、没有稳定 ABI 承诺；`.k0c` 只在不跨版本使用。
- Token 优势是中等（约 20–23%），不是数量级；`bench/ai_eval.py` 已提供多模型/修复轮次 harness 与 mock 冒烟，但本机没有模型 API 凭据，真实 A/B 数据尚未采集。
- 0.3.1 交付了纯数值子集 AOT→C 原型（`src/aot.rs` + `k0 aot`）：`fib(30)` 同机 VM 约 457 ms → C 约 5.5 ms（约 83×），尾递归求和约 211→2.9 ms（约 72×）；见 [`../bench/aot_results.json`](../bench/aot_results.json)。它不支持字符串/列表/ADT/match/闭包/模块，JIT 与全语言 AOT 仍未实现；[`ENGINE.md`](ENGINE.md) 保留后续门槛。
