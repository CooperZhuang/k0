# 0.2 执行速度优化记录

本轮只做 VM 的常数因子优化，不改变语言语义、字节码之外的接口或类型检查。优化提交 `b190f25`；基线是首个公开提交 `dae779f` 的 release 构建。下表用最终 0.2.0 release 二进制与基线重测：后续加入的模块/ADT/模式匹配/容错内建不参与这些基准负载（只保留普通 Int/闭包路径），数字包含最终版本的其他小改动。相对已优化版本的波动会受机器负载影响；以同次交替测量的倍数为准。

环境：macOS 27.3 / arm64 / Apple M2 Max，Rust 1.100.1，两棵提交各自 `cargo build --release`。原始数据：[`perf_results.json`](perf_results.json)；脚本：[`perf_compare.py`](perf_compare.py)。

## 测量口径

每个负载都是 `k0 eval "SOURCE"` 子进程墙钟时间（包含启动），预热一次不计，之后按 base/new、new/base 交替顺序各跑 7 次（`fib30` 3 次）取中位数；比较前校验两边的 stdout 完全相等。机器温度和后台负载会移动毫秒数，因此看倍数和下降百分比，不要把某个毫秒值当固定常数。

| 负载（eval 源码） | 基线 ms | 优化后 ms | 加速 | 耗时下降 |
|---|---:|---:|---:|---:|
| `fib(25)` 朴素递归 | 57.21 | 47.49 | 1.20× | 17.0% |
| `fib(30)` 朴素递归 | 603.27 | 488.77 | 1.23× | 19.0% |
| 尾递归求和 1,000,000 项 | 258.10 | 226.86 | 1.14× | 12.1% |
| `fold(\a,x.a+x,0,range(0,200000))` | 45.82 | 37.73 | 1.21× | 17.7% |
| `len(filter(\x.x%2==0,map(\x.x*2,range(0,200000))))` | 96.81 | 78.67 | 1.23× | 18.7% |
| 用闭包 `f(x)` 驱动 200,000 次循环 | 70.83 | 53.98 | 1.31× | 23.8% |

复现：

```sh
# 基线：在临时 worktree 里编译 dae779f
git worktree add /tmp/k0-base dae779f
( cd /tmp/k0-base && CARGO_TARGET_DIR=/tmp/k0-base-target cargo build --release )
K0_BASE_BIN=/tmp/k0-base-target/release/k0 python3 bench/perf_compare.py
# 清理：git worktree remove /tmp/k0-base
```

脚本默认新二进制为 `target/release/k0`，`K0_NEW_BIN` 可覆盖；也可 `--base-bin` 传基线路径。本次报告用的基线二进制是预先保存在本机的 `/tmp/k0-before-opt`（来自同一基线提交）。

## 改了什么

1. **闭包原型不再每帧克隆/查表**：`Closure` 持有 `Rc<FnProto>`，VM 在进入模块时缓存原型列表；每条指令不再按原型索引回查模块表。
2. **调用复用实参槽**：`Call` 不再为每一帧分配局部变量 `Vec`；移除被调值后直接把实参所在栈区间作为新帧的局部槽，`Return` 截断回帧基址。尾调用通过交换栈顶实参、截断并重置当前帧/指令指针完成。错误路径只在确实要报错时构造函数名，不再每次调用克隆名字。
3. **只维护调用者帧栈**：`run_frames_inner` 把当前帧放在局部变量里，`frames` 仅存放等待返回的调用者；常规调用压入旧帧，返回时弹出或直接返回。调用深度检查改为 `frames.len() + 1`，与原先包含当前帧的语义一致。
4. **高阶回调用定长实参数组**：`map`/`filter`/`fold` 的闭包回调用 `apply_args<const N: usize>(f, [Value; N], loc)`，闭包路径直接把数组填入栈槽，不再为每次回调构造 `Vec<Value>`；回调是内置函数时回退成一次 `Vec::from(args)`。

以上改动没有引入 unsafe、外部 crate 或新线程；原有确定性步数/深度预算保持。功能回归由 `cargo test` 与 `cargo clippy --all-targets -- -D warnings` 覆盖，ADT 与模块相关的回归在后续的 [`../tests`](../tests) 中继续运行。

## 没做什么

- 没有 JIT、原生 AOT 或字节码重写；只是减少每帧分配、克隆与哈希/表查询。
- 没有把简单 VM 变快成 CPython 的 CPU 密集对手：`fib(30)` 仍约 0.48 s，CPython 约 0.07 s。小任务的启动优势仍是主要体感差异；最新 K0 vs CPython 表见 [`RESULTS.md`](RESULTS.md)。
- 没有为吞吐量设计新的运行时；字符串/list 的大对象分配、闭包捕获分配仍保持原样。
