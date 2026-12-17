# 实测结果

环境：macOS 27.3 / arm64 / Apple M2 Max；下表性能与 token 数字采集于 K0 0.2.0（release），0.3 未重新采集完整性能表；CPython 3.14.5。0.3.1 正确性为 55 项测试（24 单元、29 CLI、2 示例）；AOT 原型结果另见 [`aot_results.json`](aot_results.json)，新增 JSON/字符串/目录内建、std/map、守卫/列表模式与 test JSON；详见 README 与 CHANGELOG。原始数据：[`results.json`](results.json)（源码 token）、[`runtime_results.json`](runtime_results.json)（K0 vs CPython）、[`perf_results.json`](perf_results.json)（优化前后）；优化说明见 [`OPTIMIZATION.md`](OPTIMIZATION.md)。

## 源码 token

7 个原任务，K0 与 Python 程序打印**逐字节相同**的 stdout。计数对象是完整 UTF-8 源码（含末尾换行），不是片段：

- **K0**：`k0 fmt` 规范形式（单行；只保留词法必需的空格）。
- **Python**：`tasks/*.py` 中的正常写法。
- **Python-normalized**：`ast.unparse(ast.parse(src)) + "\n"`，去掉注释/空行/原始排版后仍与 K0 输出一致。

```sh
uv run --with tiktoken --with 'tokenizers<1' python bench/token_compare.py \
    --deepseek-tokenizer /path/to/deepseek-v3-tokenizer.json --k0 target/release/k0
```

DeepSeek-V3 分词器来自 `https://huggingface.co/deepseek-ai/DeepSeek-V3/resolve/main/tokenizer.json`，SHA-256 `621ac2e32d0dba658404412318818aaa8ce8cda492e59830109d8da6b517fb41`；`o200k_base`、`cl100k_base` 来自 tiktoken 0.14.0。本轮用当前 0.2.0 二进制重跑了脚本，计数与 0.1.0 相同（这些任务没有使用新语法）。

| 分词器 | K0 | Python | K0 少用 | Python-normalized | K0 少用 |
|---|---:|---:|---:|---:|---:|
| DeepSeek-V3 | **326** | 410 | **20.5%** | 408 | **20.1%** |
| `o200k_base` | **310** | 402 | **22.9%** | 402 | **22.9%** |
| `cl100k_base` | **307** | 401 | **23.4%** | 402 | **23.6%** |

字符数合计：K0 721，Python 1,129（少 36.1%）；Python-normalized 1,114（K0 少 35.3%）。每个任务都先运行并比对三个变体的输出：K0、Python 原文件、Python 规范化等价形式；`bench/token_compare.py` 中任一对不一致就返回非零，不写结果。

逐题 token（K0 / Python / Python-normalized）：

| 任务 | DeepSeek-V3 | o200k_base | cl100k_base |
|---|---:|---:|---:|
| `t1_fib` | 25 / 32 / 32 | 24 / 32 / 32 | 25 / 32 / 32 |
| `t2_fizzbuzz` | 50 / 74 / 74 | 47 / 71 / 71 | 47 / 71 / 71 |
| `t3_quicksort` | 86 / 100 / 99 | 80 / 97 / 97 | 78 / 97 / 97 |
| `t4_wordcount` | 67 / 68 / 68 | 61 / 67 / 68 | 60 / 67 / 68 |
| `t5_tail_sum` | 25 / 39 / 39 | 25 / 39 / 39 | 25 / 39 / 39 |
| `t6_primes` | 34 / 46 / 45 | 34 / 46 / 45 | 33 / 45 / 45 |
| `t7_compose` | 39 / 51 / 51 | 39 / 50 / 50 | 39 / 50 / 50 |
| **合计** | **326 / 410 / 408** | **310 / 402 / 402** | **307 / 401 / 402** |

口径说明：

- 这是保守数字：K0 代码也显式写 `print(...)`，没有依赖 `k0 run` 自动打印顶层结果来进一步缩短；没有对 Python 做超出 `ast.unparse` 的手工压缩。
- 只测了源码 token，不包含系统提示、工具定义、错误修复往返或生成的隐藏推理 token；不能直接换算成 agent 总成本。
- 没有做模型生成 K0 的准确率 A/B，因此这些数字只证明“同一组任务、同样输出下源码更短”，不证明“模型写 K0 更容易”。
- 测的是原有 7 个任务，没有覆盖模块、ADT、模式匹配和新标准库的 token 写法；不能外推为全部语言特性的平均优势。

## 运行时间：K0 0.2.0 vs CPython

同一批任务，墙钟时间包含子进程启动与 stdout 捕获；每个任务预热 1 次后取 7 次中位数，`fib(30)` 取 3 次中位数（`eval`/`-c` 形式）。复现：`K0_BIN=target/release/k0 python3 bench/runtime_compare.py`。

| 任务 | K0 (ms) | CPython (ms) | K0 / CPython |
|---|---:|---:|---:|
| `t1_fib` (fib 25) | 47.14 | 20.06 | 2.35× |
| `t2_fizzbuzz` | 3.29 | 14.09 | 0.23× |
| `t3_quicksort` | 3.49 | 14.11 | 0.25× |
| `t4_wordcount` | 3.52 | 13.59 | 0.26× |
| `t5_tail_sum` (1,000,000) | 227.37 | 43.81 | 5.19× |
| `t6_primes` | 3.60 | 14.60 | 0.25× |
| `t7_compose` | 3.57 | 14.38 | 0.25× |
| `fib(30)` | 486.92 | 67.43 | 7.22× |

小任务里 K0 的启动优势约 4 倍；CPU 密集的递归/循环 CPython 仍更快（约 2–5 倍；`fib(30)` 约 7 倍）。K0 是简单的栈式字节码 VM，没有 JIT；它不是以吞吐量为目标。机器负载和温度会影响毫秒数，比较倍数比绝对值更稳定。

## 0.2 执行速度优化（同一 VM 的基线对比）

优化提交 `b190f25` 相对首版 `dae779f`；同一台机器上预热的子进程墙钟时间中位数，交替 base/new 顺序，stdout 相等：

| 负载 | 基线 ms | 优化后 ms | 加速 | 降幅 |
|---|---:|---:|---:|---:|
| `fib(25)` | 57.21 | 47.49 | 1.20× | 17.0% |
| `fib(30)` | 603.27 | 488.77 | 1.23× | 19.0% |
| 尾递归求 1,000,000 项 | 258.10 | 226.86 | 1.14× | 12.1% |
| `fold` 闭包回调（200k 元素） | 45.82 | 37.73 | 1.21× | 17.7% |
| `map` + `filter` 闭包回调（200k 元素） | 96.81 | 78.67 | 1.23× | 18.7% |
| 闭包调用驱动 200,000 次循环 | 70.83 | 53.98 | 1.31× | 23.8% |

改动集中在闭包原型共享、调用时复用实参槽、只维护调用者帧栈，以及高阶回调的定长实参数组路径；详见 [`OPTIMIZATION.md`](OPTIMIZATION.md)。原始数据在 [`perf_results.json`](perf_results.json)。这是一轮常数因子优化，不是 JIT；`fib(30)` 仍约 0.49 s。

## 正确性验证（与性能区分）

`cargo test`：49 项通过（22 单元、25 CLI 集成、2 示例）。`cargo clippy --all-targets -- -D warnings`：零告警。`examples/` 10 个示例从 `.k0` 与 `.k0c` 两条路径运行，输出与期望 `.out` 一致；其中 `adt.k0`、`modules.k0` 覆盖 ADT/模式匹配与模块导入，`modlib.k0` 是导入目标。
