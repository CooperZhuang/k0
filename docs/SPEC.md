# K0 语言规范 0.3.1

本文描述当前实现（`k0 0.3.1`，字节码版本 4）。`k0 spec` 输出英文紧凑规范，`k0 spec --json` 输出机读版；两者与本文应保持一致。K0 是玩票项目，本规范描述当前行为，不承诺跨版本兼容。

## 1. 源文件与词法

源文件是 UTF-8 文本。

- 空白：ASCII 空白与换行。**换行只是空白，不是条目分隔符。**
- 注释：`#` 到行尾（或文件末尾）。
- 标识符：`[A-Za-z_][A-Za-z0-9_]*`，区分大小写。关键字：`let`、`true`、`false`、`use`、`as`、`type`、`match`、`when`。
- 整数：十进制数字 `[0-9]+`，必须能放进有符号 64 位整数。没有正负号（`-1` 是一元 `-` 加 `1`）、没有浮点字面量、没有进制前缀；数字后紧跟字母/数字/下划线，或 `数字.数字`，都是 `E0004`。
- 字符串：双引号包裹。转义只有 `\n` `\r` `\t` `\0` `\\` `\"` `\u{HEX}`（1–6 个十六进制数字，必须是合法 Unicode 标量值）。原始字符（含换行）可出现在字符串里。未闭合字符串 `E0002`，非法转义 `E0003`。
- 运算符与标点：
  `+ - * / % ++ < <= > >= == != && || ! = ? : ; , . ( ) [ ] { } \ | =>`
  最长匹配：`++ >= <= == != && || =>`。单个 `|` 是类型变体/模式（arm 级 or-pattern）语法中的分隔符，**不是**二元运算符（`&&` 才是逻辑与）；单个 `&` 不是运算符（`E0001`）。没有位运算、自增、`**`。
- 其它字符（包括非 ASCII 标识符、BOM）→ `E0001`。

`1.5`、`0x10`、`1_000` 都不是合法字面量风格；`0x10` 与 `1abc` 报 `E0004`。

## 2. 语法

```ebnf
program  = [ item { ";" item } [ ";" ] ] ;
item     = use_item | type_decl
         | IDENT "=" expr
         | IDENT "(" IDENT { "," IDENT } ")" "=" expr
         | expr ;
use_item = "use" STRING [ "as" IDENT ] ;
type_decl= "type" IDENT [ "(" IDENT { "," IDENT } ")" ] "="
           variant { "|" variant } ;
variant  = IDENT [ "(" type_expr { "," type_expr } ")" ] ;
type_expr= qname [ "(" type_expr { "," type_expr } ")" ]
         | "[" type_expr "]" | "()" ;
qname    = IDENT { "." IDENT } ;
expr     = ternary ;
ternary  = or [ "?" expr ":" expr ] ;
or       = and { "||" and } ;
and      = eq { "&&" eq } ;
eq       = rel { ( "==" | "!=" ) rel } ;
rel      = add { ( "<" | "<=" | ">" | ">=" ) add } ;
add      = mul { ( "+" | "-" | "++" ) mul } ;
mul      = unary { ( "*" | "/" | "%" ) unary } ;
unary    = ( "-" | "!" ) unary | postfix ;
postfix  = primary { "(" [ expr { "," expr } ] ")" } ;
primary  = INT | STRING | "true" | "false" | qname | "()" | block
         | "[" [ expr { "," expr } ] "]" | lambda | let | match ;
block    = "(" expr { ";" expr } [ ";" ] ")" ;
lambda   = "\" IDENT { "," IDENT } "." expr ;
let      = "let" IDENT "=" expr ";" expr ;
match    = "match" expr "{" arm { ";" arm } [ ";" ] "}" ;
arm      = pattern { "|" pattern } [ "when" expr ] "=>" expr ;
pattern  = "_" | qname | INT | STRING | "true" | "false" | "()"
         | qname "(" pattern { "," pattern } ")"
         | "[" [ pattern { "," pattern } ] "]" ;
```

要点：

- 空文件是合法程序，结果类型为 `()`。
- 顶层条目之间必须有 `;`；末尾可有且仅可有一个 `;`。空条目（连续分号）非法。
- `name=expr` 是顶层值定义。`name(p1,...,pn)=expr` 是 `name=\p1...pn.expr` 的糖。
- 顶层 `use "path";` 在加载期展开（见第 3 节）。
- `type Name(a,...) = Ctor(fields) | ...;` 声明名义泛型 ADT，至少一个变体。无参数时省略 `()`；字段列表与类型参数列表都不可为空括号（`Foo()` 是语法错误，应写 `Foo`）。字段类型支持内置 `Int`/`Bool`/`Str`、`()`、`[T]`、类型参数和已声明的 ADT（可递归、可前向引用同程序中的类型声明）；不支持函数类型字段标注。
- 二元运算符都左结合，优先级由低到高：`||`、`&&`、`== !=`、`< <= > >=`、`+ - ++`、`* / %`；一元 `- !` 高于它们；调用 `f(x)` 最高。`match` 是 primary，优先于所有二元运算。
- `? :` 最低优先级。条件是一个 `or` 表达式；`then`/`else` 是完整表达式。`a?b:c?d:e` 解析为 `a?b:(c?d:e)`。
- 调用可零参数（只对内置的零参函数有意义），实参用逗号分隔；不支持尾逗号。`f(a)(b)` 解析为 `(f(a))(b)`。
- 列表：`[]`、`[e1,e2,...]`，不允许尾逗号，元素必须同类型。
- `()` 是 Unit 字面量（不是空元组）。`(e)` 是分组。`(e1;e2;...;en)` 是**块**，至少一个表达式；块尾允许一个可选的 `;`。
- 匿名函数：`\x.e`、`\x,y.e`（一至多个参数，参数名不可重复，`E0207`）。lambda 没有空参数列表语法；`\.` 这类是语法错误 `E0101`。零参数形式只用于函数定义诊断（`f()=...` → `E0104`）和内置的 `name()` 调用。
- `let x=e;body` 的 `body` 是**一个** `expr`。`let` 不能出现在绑定值里引用自己。lambda 与 let 的体向右延伸到最远；作为运算对象时用括号明确范围。
- `match e { p => body; ... }` 的 scrutinee 是完整表达式，但其后的 `{` 会终止它（不要写未括号化的、以 `{` 开头的后续表达式作为 scrutinee）。至少一个分支；分支之间用 `;` 分隔，最后可省 `;`；每个分支的 body 是一个 `expr`。分支体如果包含 `let` 的绑定，记得它的体只延伸到该 expr 结束。`match` 本身是自定界的，可以作为二元运算的操作数。
- 模式：`_` 通配；普通标识符在没有同名构造器时是变量绑定；已知空字段构造器名是空字段构造器模式；`Ctor(p1,...)` 要求至少一个子模式且必须对应有字段构造器；整数、字符串、布尔、`()` 是字面量模式；`[p1,...,pn]` 是**精确长度**列表模式（`[]` 匹配空列表；没有 rest/cons 模式）。arm 级 or-pattern `p1 | p2 => body` 在解析时展开为多个 arm（带相同守卫/分支体；`k0 fmt` 输出展开后的 arm）；嵌套模式中的 `|` 暂不支持。`pattern when guard => body` 是守卫：模式匹配并绑定变量后求值 `guard`，必须为 `Bool`；为 false 时继续尝试下一 arm。守卫 arm 不计入穷尽证明。不支持 `@` 别名和 guard 中的绑定。
- 每个顶层函数定义/lambda 的参数个数上限为 1024，超出是编译错误 `E0301`。
- 嵌套与输入上限：解析器递归计数上限 256（括号、类型表达式、模式都计入），AST 深度上限 256，推断出的类型深度上限 1024，导入嵌套上限 64，单源码文件上限 16 MiB，全部已加载源码合计上限 64 MiB，模块数上限 1024；超过报 `E0301`/`E0603`，不会以栈溢出崩溃。平铺的长列表/长调用参数列表不受此限，只受元素数/参数数上限影响。

示例：`let x=1;(print(x);x+1)` 先是绑定，再是一个块，块返回 `2`。

## 3. 模块、名字与作用域

- `use "path" as Ns;` 是命名空间导入：目标模块的扁平作用域只通过限定名 `Ns.name` 可见（不带 `Ns.` 的同名访问报 `E0201`）；点号可组合嵌套别名（`Ns.Sub.name`），可用于值、构造器模式与 `type` 字段中的类型名。它不会复制源文件，但会按别名生成一份改名后的定义；同一别名在展开后指向不同模块报 `E0206`。**没有私有导出标记**：命名空间仍暴露目标模块通过自身 `use` 能看到的全部名字。`k0 fmt` 保留 `Ns.name` 形式，`k0 types` 可能显示限定后的类型名。
- 顶层 `use "path";` 由加载器在类型检查前处理。路径不以 `std/` 开头时，相对**当前导入文件所在目录**解析；先按原路径找，找不到且路径不以 `.k0` 结尾时再尝试追加 `.k0`。路径可包含 `../`，绝对路径也合法；文件必须是可读 UTF-8，否则 `E0601`。
- 路径以 `std/` 开头时查编译器内嵌模块表（0.3 内置 `std/list`、`std/str`、`std/test`、`std/map`、`std/path`、`std/option`、`std/result`、`std/json`；`std/list.k0` 这类 `.k0` 后缀写法也可用）。未知名字 `E0604`；`std/` 永远不读文件系统。
- 每个规范路径的模块只加载一次（去重）；正在加载的活动栈上再次遇到同一模块是循环 `E0602`；嵌套超过 64 层 `E0603`。
- 导入扁平化：一个模块的全部 `use` 先按出现顺序展开（每个导入模块的条目递归地放在前面），随后才是该模块自己的非 `use` 条目。`use` 不产生运行时值。普通 `use` 的导入名字直接进入当前全局作用域（扁平）；`use ... as Ns` 则只进入限定命名空间；两种方式都没有私有导出。两个模块以扁平方式导入且定义同名顶层值/构造器时类型检查报 `E0206`。
- 顶层值定义按源码顺序检查/执行；一个定义只能看到更早的顶层值定义、内置函数、构造器（包括预置 Option/Result/Json/JField 与所有已声明类型的构造器）以及它自己。后面的**值**定义对它不可见（`E0201`）。类型声明在检查定义前全部登记，因此类型及其构造器可以前向引用（包括递归类型）。
- 顶层值定义名字在展开后的程序内唯一，不可重名，不可与内置值名或构造器名冲突（`E0206`）。类型名单独一个命名空间，不可与内置类型名（`Int`/`Bool`/`Str`/`Unit`）、预置 `Option`/`Result`/`Json`/`JField` 或已声明类型重名（`E0206`）；构造器名全局唯一并与内置值名冲突时也是 `E0206`。重复类型参数/重复参数/模式重复绑定是 `E0207`。注意 `Unit` 是保留名，但类型语法中 Unit 只写作 `()`；字段里写 `Unit` 会按未知类型报 `E0210`。
- 顶层定义经过 `let` 泛化；自引用保持单态（不支持多态递归）。类型声明参数隐式量化，每次使用构造器/模式时实例化。
- lambda 参数、`let` 绑定和 `match` 分支绑定可以遮蔽任何外层名字，包括内置名与构造器名；但模式中的已声明构造器名始终按构造器解析，不能被当作变量绑定。每个 `let`/arm 引入一个只在对应 body 可见的作用域。
- 闭包按值捕获自由变量；因为值不可变，捕获后安全。
- 顶层值定义按顺序求值一次。`name=...` 的右侧若不是 lambda，在初始化时求值；它引用自己会在运行时报 `E0409`。函数定义（lambda 值）允许自递归。构造器本身无副作用；无字段构造器是值，有字段构造器是函数值。

## 4. 类型系统

类型：

| 类型写法 | 含义 |
|---|---|
| `Int` | 有符号 64 位整数 |
| `Bool` | `true` / `false` |
| `Str` | 不可变 Unicode 文本 |
| `()` | Unit |
| `[T]` | 元素全为 `T` 的不可变列表 |
| `Name(T1,...)` | 名义 ADT 类型（含参数；无参 ADT 仅写 `Name`） |
| `(T1,...,Tn) -> R` | n 参数函数（n≥1）；`a -> b` 是单参数函数简写 |
| 单字母/字母数字（如 `a`、`a1`） | 多态类型变量 |

预置类型（每个程序自动可见）：

```text
Option(a) = Some(a) | None
Result(a,e) = Ok(a) | Err(e)
Json = JNull | JBool(Bool) | JNum(Int) | JStr(Str) | JArr([Json]) | JObj([JField])
JField = JField(Str, Json)
```

用户 `type` 声明的 ADT 是名义类型：名字或参数个数不同就不同类型。类型参数是隐式量化的变量；ADT 是递归类型时（如 `type Tree(a)=Leaf(a)|Node(Tree(a),Tree(a))`）类型仍有限（名义递归）。

函数类型是**多参数、非柯里化**的，类型层面不同参数个数不兼容。零参数函数类型 `() -> R` 只出现在内置函数 `readAll()`、`argv()`。算法是 Hindley–Milner：`let` 定义与顶层定义在推断后泛化，lambda 参数单态；没有类型标注语法、没有子类型/隐式转换/类型类。类型错误在运行前报出，错误码以 `E02` 开头（字段/构造器命名类错误码也在此区间）。

类型规则（摘要）：

- 字面量、列表、`? :`、块：列表所有元素统一；三元的两个分支统一；块的类型是最后一个元素的类型，前面的元素被求值后丢弃。
- 调用：被调类型必须是相同参数个数的函数类型；否则 `E0205`（不可调用）或 `E0204`（参数个数不对）。有字段构造器是函数类型；无字段构造器直接是 ADT 值（`None()` 这样的调用会因不是函数而报错）。
- 算术/比较：`+ - * / %` 两个 `Int` → `Int`；`++` 两个 `Str` → `Str`；`< <= > >=` 两个 `Int` → `Bool`；`== !=` 两个同类型操作数 → `Bool`；`&& ||` 两个 `Bool` → `Bool`；一元 `-` 作用于 `Int`，`!` 作用于 `Bool`。
- 条件（`? :` 的 cond）必须是 `Bool`。
- `type` 声明的字段类型解析：参数名引用类型参数；`Int/Bool/Str`、`()`、`[T]` 是内置；其他名字必须是已声明 ADT（未知 → `E0210`），应用的类型实参数量必须匹配（`E0211`）。重复构造器/类型名、保留名冲突 → `E0206`。
- 构造器方案：无字段构造器类型为 `ADT`；有字段构造器类型为 `(fields...) -> ADT`，类型参数在声明内统一量化。预置构造器的 ID/次序固定：`Some`、`None`、`Ok`、`Err`、`JNull`、`JBool`、`JNum`、`JStr`、`JArr`、`JObj`、`JField`（所有模块的构造器表都先包含它们，再按源码 `type` 顺序追加）。
- `match`：scrutinee 的类型与每个分支模式匹配的结果类型统一；分支体类型两两统一为 match 的结果类型。模式检查（`E0202`/`E0204`/`E0212`/`E0207`）：
  - 字面量模式要求对应基础类型；
  - 变量模式绑定 monomorphic 的 scrutinee 类型；同名重复绑定报 `E0207`；
  - 已知构造器模式实例化构造器方案，检查字段数、scrutinee 类型与字段子模式；已知需要字段的构造器不带字段，或非构造器被调用式模式应用，按情况报 `E0204`/`E0212`；
  - 未知但裸写的标识符按变量绑定解析（它总是能匹配），这是兜底分支的常见来源；`_` 是无绑定兜底。
- 穷尽检查是保守的（`E0213`）：**无守卫**分支是变量绑定（非构造器）或 `_` 则通过；否则 `Bool` 必须同时有无守卫的 `true` 和 `false`，`()` 必须有 `()` 分支，ADT 必须覆盖其全部构造器；其他类型（Int/Str/List/函数/尚未解析的类型变量）必须有兜底。带守卫的分支不参与覆盖或兜底证明；字面量、列表模式、嵌套可失败子模式都不参加证明。`match Some(1){Some(2)=>...;None=>...}` 通过静态检查，但值 `Some(1)` 会在运行时 `E0414`；`match [1]{[]=>...;_=>...}` 必须写 `_` 才算穷尽。不存在自动插入的失败分支。
- 发生检查：若统一类型变量会产生无限类型，报 `E0203`（例如把 `x` 应用到自身）。
- `==`/`!=` 对任意类型都有类型 `(a, a) -> Bool`，但运行期比较函数/构造器值会报 `E0407`（没有 equality type class）。`show`/`print`/`eprint` 对任意类型有类型，但运行期渲染函数/构造器值报 `E0408`。ADT 值的比较/显示递归到字段；无字段构造器显示为名字，有字段显示为 `Name(arg1, arg2)`。

内置函数的类型方案（变量按首次出现命名，非固定编号）：

| 函数 | 类型 |
|---|---|
| `print` | `a -> ()` |
| `show` | `a -> Str` |
| `len` | `[a] -> Int` |
| `slen` | `Str -> Int` |
| `chars` | `Str -> [Str]` |
| `nth` | `([a], Int) -> a` |
| `push` | `([a], a) -> [a]` |
| `concat` | `([a], [a]) -> [a]` |
| `range` | `(Int, Int) -> [Int]` |
| `reverse` | `[a] -> [a]` |
| `slice` | `([a], Int, Int) -> [a]` |
| `map` | `((a -> b), [a]) -> [b]` |
| `filter` | `((a -> Bool), [a]) -> [a]` |
| `fold` | `(((a, b) -> a), a, [b]) -> a` |
| `split` | `(Str, Str) -> [Str]` |
| `join` | `([Str], Str) -> Str` |
| `toInt` | `Str -> Int` |
| `readAll` | `() -> Str` |
| `argv` | `() -> [Str]` |
| `readFile` | `Str -> Str` |
| `writeFile` | `(Str, Str) -> ()` |
| `error` | `Str -> a` |
| `tryToInt` | `Str -> Result(Int, Str)` |
| `tryReadFile` | `Str -> Result(Str, Str)` |
| `tryWriteFile` | `(Str, Str) -> Result((), Str)` |
| `get` | `([a], Int) -> Option(a)` |
| `eprint` | `a -> ()` |
| `getEnv` | `Str -> Option(Str)` |

`k0 types FILE.k0` 打印推断结果：每个顶层定义的签名，再一行 `result : T`。构造器、类型声明与标准库导入不单独列在 `defs` 中。

## 5. 求值与内置函数

调用按值，从左到右：先求被调表达式，再从左到右求实参。值是不可变的 `Int | Bool | Str | Unit | [..] | ADT | 函数`。函数是一等值，构造器也可作一等值。闭包捕获创建时的绑定值。

- `c?a:b` 只求值选中的分支；`a&&b` 先求 `a`，为 `false` 时结果是 `false` 且不求 `b`；`a||b` 先求 `a`，为 `true` 时结果是 `true` 且不求 `b`。两者要求两个操作数都是 `Bool`。
- `let x=v;body` 求值 `v` 一次，再求值 `body`。
- `(e1;e2;...;en)` 从左到右求值，前 n−1 个值丢弃，结果是 `en` 的值。
- `match` 先求值 scrutinee 一次，再按源码顺序尝试分支：每个分支的构造器/字面量/列表长度检查失败则跳到下一个；变量绑定后，如有 `when` 守卫先求值 Bool 守卫，为 false 也跳到下一 arm。第一个成功 arm 的绑定在守卫和分支体内可见；若有结果则由该 arm body 给出。列表模式按精确长度测试并逐项读取；or-pattern 已展开为独立 arm。若没有分支匹配且没有兜底，运行时报 `E0414`。分支体处于尾位置时可以进行尾调用。
- 顶层条目从左到右执行；前面的表达式条目的值丢弃。**如果最后一个条目是表达式**，它的值是模块结果（CLI 通常打印它，除非它是 `()`）；否则模块结果是 `()`。`use`/`type` 不产生值。`k0 run`/`eval` 对最终结果的显示规则：`()` 不打印；`Str` 打印带引号转义的形式；列表打印 `[a, b]`（空格在逗号后）；ADT 打印 `Name(fields...)`；其余同 `show`。如果整个值不能被 `show`（函数/未被应用的构造器，或含它们的列表），最终结果只打印 `<fn>`。`print` 写显示形式加换行到 stdout：`Str` 原样写，其它值用 `show` 形式。`eprint` 同样但写 stderr。
- 算术检查溢出：i64 内的 `+ - *` 正常回绕以外的情况都报 `E0402`；`-i64::MIN` 与 `i64::MIN / -1`、`i64::MIN % -1` 也报 `E0402`。除以/模零报 `E0401`。`/` 向零截断（例如 `-7/2 == -3`）；`%` 的符号跟被除数（`-7%2 == -1`）。没有浮点运算。
- `++` 连接字符串（`Str ++ Str -> Str`）；列表连接用 `concat`。
- `==`/`!=` 对 `Int`、`Bool`、`Str`、`()`、列表、ADT 逐结构递归比较；ADT 先比较构造器 tag（等价于名字/类型里的变体）与字段个数，再递归字段。函数/闭包/内置/未被应用的构造器值比较报 `E0407`。不同类型比较在类型检查时已被拒绝；若用未类型检查的伪造字节码，比较返回 `false`（函数类仍报错）。
- 构造器应用：无字段构造器作为值直接是 ADT 值；有字段构造器求值为函数值，`Some(3)` 调用后得到 ADT 值。`map(Some,xs)` 等把构造器当普通函数传入。字段值保持参数顺序。

### 内置函数行为

| 函数 | 行为与边界 |
|---|---|
| `print(v)` | 写显示形式加换行到 stdout，返回 `()`；`Str` 原样写；函数/构造器值 → `E0408`；写失败 → `E0411` |
| `show(v)` | 返回 K0 风格文本：`Str` 带引号并按 `quote_str` 转义；列表为 `[a, b]`；ADT 为 `Name(args...)`；函数/构造器 → `E0408` |
| `eprint(v)` | 同 `print` 但写 stderr；写失败 → `E0411`；返回 `()` |
| `len(xs)` | 列表元素个数 |
| `slen(s)` | Unicode 标量值（`char`）个数，不是字节数 |
| `chars(s)` | 每个 Unicode 标量值对应的单字符字符串列表 |
| `nth(xs,i)` | 0 起始下标；非负且 `< len(xs)`，否则 `E0405` |
| `get(xs,i)` | 安全访问：越界（含负下标）返回 `None`，否则 `Some(x[i])`；不会报错 |
| `push(xs,x)` | 返回在末尾追加 `x` 的新列表 |
| `concat(xs,ys)` | 返回 `xs` 后接 `ys` 的新列表 |
| `range(a,b)` | 半开区间 `[a,b)` 的整数列表；`a>=b` 返回 `[]`；元素过多为 `E0413` |
| `reverse(xs)` | 反转后的新列表 |
| `slice(xs,a,b)` | 半开区间 `[a,b)`；要求 `0<=a<=b<=len(xs)`，否则 `E0405`；负下标不表示从尾部数 |
| `map(f,xs)` | `f` 单参数；对每个元素依次调用，保持顺序；支持闭包/内置/构造器 |
| `filter(f,xs)` | `f` 单参数且返回 `Bool`；保留使其为 `true` 的元素，保持顺序 |
| `fold(f,z,xs)` | 左折叠：`acc=z`，对 `x in xs` 依次 `acc = f(acc,x)`，返回 `acc` |
| `split(s,sep)` | 非空分隔符，否则 `E0410`；按分隔符切分，保留空串片段 |
| `join(xs,sep)` | 用 `sep` 连接字符串列表 |
| `toInt(s)` | 可选前导 `+`/`-` 加十进制数字，不允许空白或其他字符，须在 i64 范围；否则 `E0406` |
| `tryToInt(s)` | 同 `toInt` 的语法，但返回 `Ok(n)` 或 `Err(消息)`，从不因解析失败终止 |
| `readAll()` | 第一次调用读 stdin 到 EOF 并缓存；后续调用返回同一个字符串；UTF-8 解码失败或读失败 → `E0411` |
| `argv()` | 返回 `--` 之后的程序参数列表（不包含文件路径或 `eval` 的源码） |
| `readFile(path)` | 以 UTF-8 读取整个文件为 `Str`；I/O 或 UTF-8 失败 → `E0411` |
| `tryReadFile(path)` | 同 `readFile`，失败返回 `Err(消息)`，成功 `Ok(text)` |
| `writeFile(path,content)` | 创建/截断文件并写入 UTF-8 字节，返回 `()`；失败 → `E0411` |
| `tryWriteFile(path,content)` | 同 `writeFile`，失败返回 `Err(消息)`，成功 `Ok(())` |
| `error(msg)` | 以 `msg` 触发运行期错误 `E0412`；类型上可出现在任何位置（返回多态 `a`） |
| `getEnv(name)` | 查环境变量：存在且为合法 Unicode 时 `Some(value)`，否则 `None` |
| `replace(s,from,to)` | 非空 `from` 的字面量替换（不重叠，全部出现）；空 `from` → `E0410` |
| `startsWith(s,p)` / `endsWith(s,q)` / `contains(s,needle)` | 字面量前后缀/子串判断；`contains(s,"")` 为 true |
| `upper(s)` / `lower(s)` | Unicode 大小写映射 |
| `repeat(s,n)` | 连接 n 份；`n<=0` 返回空串；结果大小溢出 → `E0413` |
| `chr(code)` / `ord(s)` | Unicode 标量值→单字符字符串；单字符字符串→码点；非法 → `E0410` |
| `tryReadDir(path)` | 目录条目名（非路径）排序列表 → `Ok([Str])`；OS/非 UTF-8 错误 → `Err(Str)` |
| `tryMakeDir(path)` / `tryRemoveFile(path)` / `tryRemoveDir(path)` | 创建（含父目录）/删除文件/删除空目录；`Ok(())` 或 `Err(Str)` |
| `tryCurrentDir()` | 当前工作目录 `Ok(Str)` 或 `Err(Str)` |
| `exists(path)` | 路径存在（跟随符号链接）→ Bool |
| `jsonParse(s)` | 严格 JSON → `Result(Json,Str)`；仅支持 i64 整数，拒绝小数/指数/尾逗号/前导零；嵌套上限 256 |
| `jsonStringify(j)` | 预置 `Json` 值 → 紧凑 JSON（Unicode 直出）；非 Json 运行期值 → `E0498`，嵌套超过 256 → `E0413` |
| `std/list`（内嵌模块） | `take(n,xs)`、`drop(n,xs)`、`last(xs)`、`any(f,xs)`、`all(f,xs)`、`sum(xs)`、`dropWhile(f,xs)`、`takeWhile(f,xs)`、`sortBy(lt,xs)`、`sortInts(xs)`；均为 K0 源码实现，`use "std/list";` 或 `use "std/list.k0";` 导入 |
| `std/str`（内嵌模块） | 导入 `std/list` 并提供 `isSpace(c)`、`trimStart(s)`、`trimEnd(s)`、`trim(s)`、`lines(s)`、`words(s)`；`lines` 按 `\n` 切分，`words` 按空格切分并去空片段 |
| `std/test`（内嵌模块） | `assert(cond,msg)` 与 `assertEq(actual,expected,msg)`，失败调用 `error` 产生 `E0412`；供 `k0 test` 文件使用，也可手动导入 |
| `std/map`（内嵌模块） | 关联列表 `Map(k,v)` / `Entry(k,v)`（O(n)）：`emptyMap`、`mapEntries`、`mapSize`、`mapGet`、`mapHas`、`mapPut`、`mapRemove`、`mapKeys`、`mapValues`、`mapFromList`；键须支持 `==`（不能是函数） |
| `std/path`（内嵌模块） | POSIX 风格字符串路径辅助：`pathJoin`、`basename`、`dirname`、`extname`、`isAbsolute`；不做文件系统解析、不处理 Windows 盘符 |
| `std/option`（内嵌模块） | `isSome`、`isNone`、`optionOr`、`optionMap`、`optionAndThen` |
| `std/result`（内嵌模块） | `isOk`、`isErr`、`resultOr`、`resultMap`、`resultAndThen`、`resultMapErr` |
| `std/json`（内嵌模块） | 薄封装：`parseJson`/`toJson` 别名、`jsonField(json,key)` 与 `jsonIndex(json,i)` → `Option(Json)`；核心 JSON ADT 是预置类型 |

未受额外内存配额约束的字符串操作（`++`、`join`、`replace`、`upper`、`lower`、`readAll`、`readFile`）只受可用内存限制（`repeat` 仅检查长度溢出）。返回列表的内置函数受下方 1,000,000 元素上限约束；`reverse`、`slice`、`filter` 不增大长度。标准库的列表辅助函数基于这些内置实现，因此长列表的 `sortBy`/`takeWhile` 等会有递归与分配开销，并受同一调用/步数预算约束。

## 6. 尾部调用与资源边界

- **尾调用**：函数体中处于尾位置的调用（函数体最后的结果、`? :` 两分支、`&&`/`||` 最后求值的一侧、`let` 的 body、块的最后一个表达式、`match` 分支体）用 `TailCall` 编译；被调是闭包时复用当前栈帧，被调是内置函数时调用后直接返回当前帧，被调是非空构造器时在当前位置构造 ADT 值并返回当前帧。调用者栈不增长。顶层表达式不是函数体，不做尾调用优化。
- **调用帧上限**：默认 10,000 个活动帧（含 `<main>`）；`--max-depth N` 可调。通常递归增长帧；尾调用不增长。超过报 `E0404`。
- **高阶回调嵌套**：内置函数 `map`/`filter`/`fold` 调用函数值时使用独立的小 VM 执行帧。内部 `host_depth` 计数上限是 128，且包含最顶层执行上下文；从用户代码算，最多允许约 127 层嵌套高阶回调，超过同样报 `E0404`。
- **步数预算**：每条执行的字节码指令计 1 步；构造器模式测试、列表长度测试、取字段/列表元素、守卫求值、分支失败和内置函数回调中的指令同样计数。默认 100,000,000 步；`--max-steps N` 可调；超过报 `E0403`。这是确定性上限，不依赖墙钟时间。
- **列表长度上限**：1,000,000。运行期的 `range`、`chars`、`split`、`push`、`concat`、`map` 在结果会超限时，于分配前报 `E0413`。源码列表字面量超过上限由编译器更早报 `E0301`；字节码里大于上限的 `MakeList` 由加载校验报 `E0503`。`filter`、`reverse`、`slice` 不增大长度。
- **模式匹配**：每个构造器/字面量/列表长度测试、字段或列表元素读取、守卫求值都是 VM 指令并计入步数；没有回溯、编译器不为模式分配额外堆结构（除 scrutinee/字段/列表元素的临时局部槽）；匹配失败的临时值由局部栈槽管理。
- **深层值的宿主栈**：ADT/list 值的释放、`show` 与 `==`/`!=` 的结构遍历使用显式工作栈而不是 Rust 递归；例如嵌套 20,000 层的递归 `Nat` 可以正常构造、显示、比较和释放，不会因宿主栈溢出 SIGABRT。此类值仍计入正常步数预算（构造它们需要相应步数）。
- **导入/输入边界**：最多 64 层嵌套导入、1024 个模块、单文件 16 MiB、全部已加载源码合计 64 MiB（超限 `E0301`/`E0603`）；导入总字节数有硬上限，但 `use` 在编译期执行，不受 `--max-steps` 限制，没有编译墙钟超时。
- 没有栈溢出信号或 panic 暴露给用户：类型良好程序的失败都走带错误码的诊断；伪造字节码的不变量破坏报 `E0498`/`E0503`。

## 7. 诊断、退出码与 JSON

文本诊断写 stderr：

```text
error[E0202]: right operand of `+`: expected Int, found Str
 --> file.k0:3:5
  |
3 | x=1+"a"
  |     ^^^
```

运行期错误还会在上述片段之后附加调用栈（最内层在前，最多 32 条）；静态类型错误没有 `at` 行。每个 span 都带有原始文件：被导入模块的错误指向该模块自己的文件名与局部行号，文本 `--> path:line:col`，trace 行 `at fn (path:line:col)`。

`--json` 时诊断以单个 JSON 对象写到 stdout（不是 stderr），格式：

```json
{"ok":false,"error":{"code":"E0401","message":"division by zero in `/`","file":"file.k0","line":1,"col":10,"endLine":1,"endCol":13,"trace":[{"function":"<main>","file":"file.k0","line":1,"col":10}]}}
```

- `line`/`col` 从 1 开始，是该文件内的局部列（按 Unicode 标量值计数）；`file` 是原始文件路径（导入文件为规范路径，内嵌标准模块如 `std/test`）。旧版本没有 `file` 字段；0.2 起只要诊断有 span 就带 `file`。字节码加载错误（`E0501`–`E0503`）通常没有源码位置，因此没有 `file`/`line`/`col`。存在 `notes` 时是字符串数组；trace 条目各自带 `function` 与（若有）`file`/`line`/`col`。
- `check --json` 成功：`{"ok":true,"defs":[{"name":"fib","type":"Int -> Int"}],"result":"Int"}`。`defs` 是展开后的顶层值定义（不列出类型、构造器、`use`）。
- `run`/`check` 的 `--json` 也覆盖输入文件读取失败与模块加载失败（`E0411`/`E0601` 等）；模块错误按导入者或被定位文件的 span 定位。CLI 用法错误（缺参、未知选项）仍写纯文本 stderr。命令行实参（包括 `--` 之后的程序参数）必须是合法 UTF-8；非法字节会在启动时以 stderr 指名参数序号并退出 2。
- `k0 test [--json] [--filter SUBSTR] [--max-steps N] [--max-depth N] ...` 对退出码有单独约定：每个测试文件作为独立用例；该文件的加载/解析/类型/编译/运行期失败都按该用例失败计入汇总，并让 `k0 test` 退出 1（不因某个测试文件的源码错误退出 2）；只有 CLI 用法错误、路径不存在、无 `.k0` 文件/过滤后无匹配才退出 2。`--json` 捕获每个用例的 stdout/stderr 并输出单个报告对象（不使用进程真实输出），`--filter` 只按路径子串筛选，预算按文件生效。
- 管道提前关闭：VM 内置 `print`/`eprint` 写 stdout/stderr 失败报 `E0411`（退出 1）；打印最终结果失败同样报 `E0411`（退出 1）。`spec`、`dis`、`types`、`check --json` 等信息型输出忽略断开管道导致的写错误并正常退出。
- `run`/`eval` 的 `--json` 只改变错误输出；成功值仍按 K0 显示形式写到 stdout。若程序先 `print` 后运行期出错，此前 stdout 已有输出，`--json` 只在 stdout 追加诊断；机器调用方应结合退出码。
- `k0 test` 人类模式：每个文件的失败诊断打印到 stderr，测试文件自身的 stdout 原样流出。JSON 模式在 `tests[].stdout/stderr` 返回捕获文本、失败时附 `error` 对象；`ok` 表示全部通过。退出码：`0` 成功；`1` 运行期错误或任一测试失败；`2` 词法/语法/类型/编译/字节码加载/CLI/I/O 错误（包括 `k0 test` 的坏路径/无文件），但测试文件内部错误在 `k0 test` 中按失败用例计 1。

错误码表（42 个）：

| 码 | 含义 |
|---|---|
| E0001 | 非法字符（如单个 `&`、非 ASCII 标识符） |
| E0002 | 字符串未闭合 |
| E0003 | 非法转义 |
| E0004 | 非法整数字面量（溢出、后缀、浮点写法） |
| E0101 | 意外 token（含空 match、坏模式等语法） |
| E0102 | 意外到达文件末尾 |
| E0104 | 空参数列表的函数定义（`f()=...`；lambda 缺参数名是 E0101） |
| E0201 | 未绑定名字 |
| E0202 | 类型不匹配 |
| E0203 | 无限类型（occurs check） |
| E0204 | 调用参数个数不对 / 构造器模式字段数不对 |
| E0205 | 值不可调用 |
| E0206 | 顶层重名、类型/构造器/内置保留名冲突 |
| E0207 | 重复参数名、重复类型参数、模式重复绑定 |
| E0210 | 未知类型名（`type` 字段） |
| E0211 | 类型参数个数不对（或类型参数/内置类型被传参） |
| E0212 | 非法模式构造器（非构造器被用于 `p(...)`） |
| E0213 | 保守穷尽检查失败（非穷尽 match） |
| E0301 | 超过编译器/类型检查规模、AST/解析器/类型深度限制 |
| E0401 | 除以/模零 |
| E0402 | 整数溢出 |
| E0403 | 步数预算耗尽 |
| E0404 | 调用栈深度 / 高阶回调嵌套超限 |
| E0405 | 下标或切片越界 |
| E0406 | `toInt` 转换失败（非 `tryToInt`） |
| E0407 | 比较函数/构造器值 |
| E0408 | 打印/`show` 函数/构造器值 |
| E0409 | 全局值在初始化前被读取 |
| E0410 | 非法内置函数实参（如空分隔符） |
| E0411 | I/O 错误（含 eprint/最终结果写失败） |
| E0412 | 程序调用 `error()`（含 `std/test` 断言失败） |
| E0413 | 运行期列表操作结果超限（列表字面量超限是 E0301） |
| E0414 | 运行期没有模式分支匹配（嵌套可失败模式的兜底） |
| E0498 | 结构化字节码违反运行期不变量 |
| E0501 | 不是 K0 字节码（魔数不符） |
| E0502 | 字节码版本不支持 |
| E0503 | 字节码格式/校验失败 |
| E0504 | `k0 aot` 原型不支持的子集（非数值语言特性；见 §9） |
| E0601 | 导入模块找不到/不可读（非 UTF-8 或 I/O 失败） |
| E0602 | 导入循环 |
| E0603 | 导入嵌套超过 64 层 |
| E0604 | 未知内嵌 `std/` 模块 |

`k0 explain CODE` 给出每个码的英文解释与修正提示；`k0 explain` 列出全部。所有错误码由测试核对：源码中使用的错误码必须在登记表中，登记表中的每个码都有测试触发。

## 8. 字节码文件 `.k0c`

`k0 compile` 写一个自包含模块，全部多字节整数为小端 u32（`Int` 常量是 u64 位模式 / i64 小端 8 字节）。布局（版本 4）：

```text
"K0BC"                     4 字节魔数
version                     u32 = 4
source_count                u32；随后每个源文件：
                              name string; text string（加载顺序；span 是拼接后的全局偏移）
constants                  count u32；随后按 tag 的常量：
                              0 Unit | 1 Int(i64→8B) | 2 Bool(1B 0/1)
                              3 Str(string) | 4 Builtin(id u8) | 5 Ctor(id u32)
protos                     count u32；随后每个原型：
                              name string; arity u32; num_locals u32;
                              num_captures u32; code_len u32;
                              code: 每条 1 字节 opcode + 仅需操作数时的 u32 操作数;
                              locations count u32 (= code_len);
                              每条指令一对 u32 start/end 字节偏移
ctors                      count u32；随后每个构造器：
                              name string; arity u32（ID 为序列下标）
globals                    count u32；随后每个名字 string
```

`string = u32 字节长度 + UTF-8 字节`。`main` 固定是原型 0，arity=0、captures=0，其余原型由 `MakeClosure` 引用；全局槽只保存顶层值名（内置名与构造器作为 `Builtin`/`Ctor` 常量出现）。`ctors` 固定至少含预置构造器（Some=0、None=1、Ok=2、Err=3，随后 JNull=4、JBool=5、JNum=6、JStr=7、JArr=8、JObj=9、JField=10）；用户类型按 `type` 源码顺序追加 ID。每个 `Module`（包括没有用户类型和导入的模块）都带完整 `ctors` 表与 `sources` 列表。

指令集（操作数省略时无操作数）：`Const`, `LoadLocal`, `LoadCapture`, `LoadGlobal`, `DefineGlobal`, `MakeClosure`, `Call`, `TailCall`, `Jump`, `JumpIfFalse`, `Return`, `Pop`, `Add`, `Sub`, `Mul`, `Div`, `Mod`, `Eq`, `Ne`, `Lt`, `Le`, `Gt`, `Ge`, `Concat`, `Neg`, `Not`, `MakeList`, `SetLocal`, `TestCtor`, `GetField`, `MatchFail`, `ListLenEq`, `GetIndex`（后二者为 0.3 的精确列表模式：测试长度、按下标读取）。`Constant::Ctor(id)` 在 `Const` 时按 `ctors[id].arity` 产生 ADT 值（0 字段）或构造器函数（>0 字段）；`Call`/`TailCall`/高阶回调用该函数时会分配 `AdtValue { ctor, fields }`。

加载时验证（失败是 `E0503`，魔数/版本不符是 `E0501`/`E0502`），至少包括：

- 至少一个源文件、至少一个原型；main 的 arity/captures 为 0；每个原型 arity ≤ num_locals；code 非空且以 `Return` 结尾；locations 数量与 code 相同且不超出拼接源码总长度；重复的捕获/局部数量上限。
- 常量索引、局部变量索引、捕获索引、全局索引、原型索引、跳转目标、调用参数数、`MakeList` 元素数、`GetField` 字段索引、`ListLenEq` 长度与 `GetIndex` 下标都在范围/上限内；`Builtin` id 合法；`Constant::Ctor` 与 `TestCtor` 的构造器 id 在 `ctors` 范围内；常量是有效 UTF-8。
- 反序列化对输入做边界检查，不预分配与长度字段相称的不可信内存；截断、尾部多余字节、未知 tag/opcode 都是错误而不是 panic。运行期仍对栈下溢、非函数调用、错误的操作数类型（`TestCtor`/`GetField` 需 ADT 值）、构造器参数个数不符等报 `E0498`（正常类型检查后的源码不会走到）。

反汇编：`k0 dis FILE.k0c`（也可对 `.k0` 先编译）列出常量、全局名、构造器表、每个原型的指令、源码行列与全局/常量注释。

## 9. 版本与限制

- 语言/CLI 版本 0.3.1；字节码格式版本 4。`.k0c` 不跨不兼容版本；用当前 `k0` 重新编译源码。由 `.k0` 源码运行时会现场加载导入并编译，无需缓存。
- `k0 spec --json` 是机器可读的规范副本：包含 `version`、`grammar`、`types`、`semantics`、`limits`（含 `max_import_depth`、`max_source_bytes`、`max_total_source_bytes`、`max_modules`）、45 个内置函数（`name`/`type`/`doc`）、42 个错误（`code`/`title`/`detail`）。内嵌标准库（list/str/test/map/path/option/result/json）的函数是 K0 源码（JSON 的 `Json` 类型与 `jsonParse`/`jsonStringify` 是预置 ADT/内建），不在 `builtins` 数组里，`k0 spec` 只列出内建函数与其类型方案。
- `k0 aot [-o OUT.c] FILE.k0` 是 **实验性纯数值子集** AOT→C 原型：只有顶层数值函数（参数/返回为 Int/Bool 的可用子集）、Int/Bool 字面量、直接顶层调用、算术/比较/布尔运算符、一元 `-`/`!`、`?:` 与最终 Int 表达式会被接受；自尾调用（包括处于尾位置的 `&&`/`||` 的右侧）编译为循环，对其他函数的调用是普通 C 调用（不做跨函数尾调用优化）。扁平 `use` 数值模块会被加载器展开后接受（仅当展开后没有类型声明等非子集条目）；命名空间限定名（带点）、列表、字符串、ADT、match、let、闭包、内建、类型声明等以 `E0504` 拒绝。生成的 C 需用宿主 C 编译器（如 `cc -O3`）编译；溢出/除零检查在生成的运行时 helper 中模拟，错误文本不是字节码 VM 诊断的完整替代。它是原型，不参与 `k0 run` 的执行路径。
- 未实现且不在规范中的特性不应被当作“将来一定会有”：包管理器/版本锁/私有导出、浮点、record/结构体、嵌套 or 模式、列表 rest/cons 模式、完整嵌套穷尽分析、异常捕获、可变引用、并发、宏、FFI、JIT、全语言原生 AOT 目标、LSP/编辑器集成、测试隔离执行。0.3 已有测试过滤与 JSON 报告；0.3.1 有纯数值 AOT→C 原型，JIT/完整 AOT 未实现（见 [`ENGINE.md`](ENGINE.md)）。
- `k0 test` 是文件级运行器：一个文件里的顶层表达式全部执行，文件以 Unit 结束最干净；它没有单测函数自动发现语法（用 `std/test` 的断言和文件组织测试），目录会运行其中全部 `.k0` 文件，`--filter` 按路径子串筛选，每个文件是一个用例（文件内部无独立超时；可用 `--max-steps`/`--max-depth` 做确定性预算）。标准库 `sortBy`/`takeWhile` 等是递归 K0 实现，`std/map` 是 O(n) 关联列表，不是优化过的哈希表/内建排序。
- `k0 fmt` 只解析当前文件，不加载 `use` 的目标；它保留 `use` 项并按规范形式输出。导入不存在不会阻止格式化单个文件，但编译/运行会报 `E0601`。`k0 fmt` 基于 AST，**注释不会被保留**；`-w` 会覆盖原文件，使用前请备份或用版本控制。
