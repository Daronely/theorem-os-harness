# TheoremOS 与原生 Codex 的同模型 Lean 解题对照

## 模型逐题写证明的 harness 对照

双方各从新会话运行十二题，使用同一 Codex 二进制、同一模型 `deepseek-flash/high`、同一 Lean 版本与每题 240 秒限时。TheoremOS 使用 `--no-original-tactics`。24 次运行均核对了模型请求、成功编辑的工具事件和独立裁判收到的源码哈希。两端都通过 12/12。原生 Codex 累计 345.771 秒，TheoremOS 累计 498.211 秒，多用 44.1%。TheoremOS 请求 54 次，其中 49 次有完整用量回执，合计至少 312,845 个 token。原生 99 次请求回执齐全，合计 426,016 个 token。逐题先后交替，每题每端只运行一次。[逐题报告](/data/lzh/workspace/outputs/theoremos-12case-model-paired-20261203.sma607h6/REPORT.md)

TheoremOS 在 7 题上更快。递归求和题用时 239.072 秒，原生为 54.278 秒，单题多用 184.794 秒，超过其余十一题合计节省的 32.354 秒。[模型编辑、用量与计时明细](/data/lzh/workspace/outputs/theoremos-12case-model-paired-20261203.sma607h6/comparison.json)

## 完整系统的函数归纳

最终版在同一组十二题上独立通过 12/12，累计到判分 59.202 秒，比本轮开始的 140.127 秒少 57.8%，比同模型原生 Codex 的历史成绩 342.853 秒少 82.7%。各系统每题运行一次，模型为 `deepseek-flash/high`，每题限时 240 秒。11 题由固定策略零请求通过。仅 `04-reach` 使用模型，全部 3 次请求均收到了用量回执，共 12,925 个 token。[四组逐题结果](/data/lzh/workspace/outputs/theoremos-12case-funinduction-20261203.2zm7hwja/VERSIONS.md)

当结论提及一个可识别的本地递归函数时，固定策略可以尝试沿该函数的递归规则归纳。在此前需要模型的 `06-prefixes` 和 `06-orbit` 上，到独立判分用时分别从 27.200 秒、54.769 秒降至 3.304 秒、3.336 秒。策略先在三种评测外递归样例上验证，之后用于冻结题。最终源码补充了一个 TypeScript 返回类型标注，重新构建的三个运行包与参评版本的 SHA-256 均一致。[真实 Lean 回归测试](/home/lzh/theorem-os/tests/originalFunctionInduction.test.ts) · [构建核对](/data/lzh/workspace/outputs/theoremos-funinduction-source-20261203.ahwb8LIi/equivalence.log)

## 泛化归纳变量

在直接归纳未能关闭目标时，Lean 4.36.0 的固定策略会尝试先清除无关参数，或将仍在命题中的参数泛化，再作归纳。评测外的两个回归用例分别覆盖了递归中改变的累加器和遮挡归纳变量的无关参数。本版和上一版均通过 12/12，零模型请求通过从 8 题增至 9 题，模型请求从 16 次降至 9 次。全套耗时由 140.127 秒升至 159.934 秒，主要差在 `06-prefixes` 从 27.200 秒增至 65.154 秒。原生历史基线为 342.853 秒。本版 8 份完整回执合计至少 40,695 个 token。[三方逐题结果](/data/lzh/workspace/outputs/theoremos-12case-next-20261203._zro6pnp/THREE-WAY.md)

## 首版通用归纳

首版通用归纳与历史原生 Codex 均独立通过 12/12。用同一 `deepseek-flash/high` 模型和每题 240 秒限时，TheoremOS 从启动到独立判分累计 140.127 秒，原生 342.853 秒，少用 59.1%。该版每题运行一次，十题更快，十二题均正常收尾。模型请求为 16 次对 93 次。TheoremOS 有四次请求缺完整用量回执，已记录至少 65,023 个 token，原生为 436,210 个。[逐题成绩与版本对照](/data/lzh/workspace/outputs/theoremos-12case-induction-20261203.l5tpz2g6/THREE-WAY.md) · [用量与收尾](/data/lzh/workspace/outputs/theoremos-12case-induction-20261203.l5tpz2g6/OUTCOMES.md)

在 Lean 4.36.0 上，固定策略末尾新增一次通用归纳尝试。正式复测中，零模型请求通过的题从五道增至八道，包括此前耗时 230.077 秒的递归求和题，本次含独立验收用时 3.195 秒。八题合计用时 25.629 秒，历史原生为 217.754 秒。仍需模型的四题合计 114.498 秒，历史原生为 125.099 秒。[独立运行登记](/data/lzh/workspace/outputs/theoremos-12case-induction-20261203.l5tpz2g6/registration.json) · [评测外递归与兼容性验证](/data/lzh/workspace/outputs/theoremos-neutral-induction-20261203.dTn4dksB/verification.json)

## 标准库环境与 Lean 工具反馈

这版的附加配对重跑未使用新增的归纳策略。递归求和题上 TheoremOS 超时未通过，原生 Codex 在 187.425 秒通过。各轮原生或模型路径的单次用时会波动。[独立配对报告](/data/lzh/workspace/outputs/theoremos-levels-final-20261203.o8lbuup0/REPORT.md)

单代理的首轮提示现在按已核验的环境说明 Mathlib 策略是否可用，并给出嵌套 Lean 项目的临时探测文件位置。已构建的 CLI 使用随包的诊断命令。该版十二题独立通过 12/12，累计用时为 241.993 秒，相对原生历史十二题少用 29.4%。上一版递归求和题的工具输出中，有 12 次夹杂了无关的 tsconfig 权限报错、3 次报告未知策略、1 次因探测文件路径出错。该版同题的 5 次工具返回中三项均为零。[三方对照](/data/lzh/workspace/outputs/theoremos-12case-final-20261203._j49j6z6/THREE-WAY.md)

## 保存后自动检查

加入保存后自动检查的构建在全部十二道冻结题上独立通过 12/12，并且每份证明都在时限内由 TheoremOS 验收并正常退出。原生 Codex 历史成绩也是 12/12，到独立裁判的总用时为 342.853 秒，TheoremOS 为 380.954 秒，原生快 38.101 秒。TheoremOS 在 10 道题上更快，递归数列求和题使用了 230.077 秒。5 题由固定 Lean 策略零模型请求通过，另外 7 题均在编辑保存后触发宿主检查。请求数为 TheoremOS 34 次、原生 93 次。TheoremOS 有 7 次请求缺完整用量回执，已确认至少 208,806 个 token，原生为 436,210 个。两组各题的原生基线均来自该题首次运行，两端模型为 `deepseek-flash/high`，每次 240 秒。[逐题对照](/data/lzh/workspace/outputs/theoremos-12case-saved-edit-20261203.dm8seqn9/REPORT.md) · [逐题验收与回执](/data/lzh/workspace/outputs/theoremos-12case-saved-edit-20261203.dm8seqn9/OUTCOMES.md)

## 提前返回 Lean 反馈与自动验收

第二轮把单代理的编辑路径、临时目录和诊断命令放进首轮提示。Lean 简报保留位置、错误目标与退出码。递归数列题的首次宿主诊断从第 139 秒提前到第 21 秒。修复后的十二题独立通过数为 12/12，对照的原生历史成绩同为 12/12。从启动到公共裁判判分，TheoremOS 累计 501.458 秒，原生 342.853 秒。TheoremOS 有 11 份内部结案结果。递归数列题的有效证明约在第 198 秒写入，执行器在第 240 秒超时后由外部裁判接受。[全套复测](/data/lzh/workspace/outputs/theoremos-12case-retest-20261203.2wwwi042/REPORT.md) · [诊断时间](/data/lzh/workspace/outputs/theoremos-solo-feedback-20261203.fRnTcclq/feedback-measurement.json)

在针对该题的额外配对中，两个系统各从新的独立工作区尝试一次，均在 240 秒超时且候选未通过。原生首轮的 83.816 秒成绩在这次尝试中未复现。[单题配对](/data/lzh/workspace/outputs/theoremos-levels-pair-20261203.PYZmJ9Ri/REPORT.md)

针对已写出有效证明却没有结案的情况，后续构建在原生编辑工具保存文件后，会在临时工作树检查同一源码版本。检查成功后，宿主停止写入并重新核验实际保存的文件。在真实 Lean 的受控回放中，写入进程保存此前获裁判接受的证明后保持运行，宿主在保存后 0.871 秒发出停写请求、11.974 秒完成内部验收、13.203 秒获独立裁判通过。回放只测交付延迟，复用的证明不进入解题计分。[离线回放](/data/lzh/workspace/outputs/theoremos-saved-edit-replay-20261203.wxvruyj8/run-4n1bwmvb/replay.json)

## 首轮对照

2026-12-03，两套系统在六道新题上都通过了 6/6。TheoremOS 累计耗时 98.837 秒，原生 Codex 为 128.923 秒，缩短 23.3%。TheoremOS 在存在量词、Option 组合和定长位向量三题上只用了固定 Lean 策略，独立裁判确认了这三份零模型请求的证明。另六道题上，原生通过 6/6，TheoremOS 通过 5/6。按通过数优先的口径，原生在全部十二题中领先一题。[新六题报告](/data/lzh/workspace/outputs/theoremos-holdout-solver-20261203.jzeJpeGM/REPORT.md) · [原六题复跑](/data/lzh/workspace/outputs/theoremos-six-case-ablation-20261203.ti19x7ku/REPORT.md)

| 新六题 | TheoremOS | 原生 Codex |
|---|---:|---:|
| 独立 Lean 验收 | 6/6 | 6/6 |
| 零模型请求通过 | 3/6 | 0/6 |
| 六题求解总用时 | 98.837 秒 | 128.923 秒 |
| 上游模型请求 | 12 | 46 |
| 输入 token（含缓存） | 75,761 | 186,032 |
| 输出 token | 6,711 | 10,453 |
| 总 token | 82,472 | 196,485 |

固定策略命中的三题合计节省 34.55 秒。需要模型的三题中，TheoremOS 在图映射和表达式代换上较快，高阶迭代用时 54.21 秒，原生为 40.00 秒。这后三题 TheoremOS 合计用时比原生多 4.47 秒。[逐次请求与 Lean 验收记录](/data/lzh/workspace/outputs/theoremos-holdout-solver-20261203.jzeJpeGM/comparison.json)

两端均使用同一 Codex 0.172.0 可执行文件、同一网关、同一模型 `deepseek-flash` 和 `high` 推理强度。每题每个系统从独立工作区运行一次，限时 240 秒，六题交替决定哪个系统先运行。题面由评测者事先拟定并冻结。首先比较通过数，通过数相同时比较全部题目的累计用时。求解计时从执行器启动到退出，包括 TheoremOS 自身两次核验，公共 Lean 4.36.0 裁判在两边退出后检查原始命题及公理依赖。[评测合同](/data/lzh/workspace/outputs/theoremos-holdout-solver-20261203.jzeJpeGM/contract.json) · [评测口径](decisions/0013-solver-comparison.md)

新版单代理在请求模型前尝试仓库既有的固定策略，试探时限取 5 秒和剩余解题时间十分之一的较小值，同时受证明检查时限约束。候选只有通过全部目标的内核检查才会进入正式工作区并接受最终验收。未命中时模型从原始源码继续。另一次同路径回放中，压缩重复权限说明使首个模型请求从 81,475 字节降到 17,958 字节，两次回放中的 370 条权限规则及四个工具相同。[固定策略决策](decisions/0014-pre-model-lean-tactics.md) · [上下文对照](/data/lzh/workspace/outputs/theoremos-solver-eval-20261203.eV019Bai/context/REPORT.md)

首轮在另一组六道题上评估了已压缩上下文、尚未加入固定策略的版本。该版通过 5/6，原生为 6/6，累计用时为 385.034 秒和 200.964 秒。递归数列求和题在 TheoremOS 上超时。该组旧版有一份请求回执缺失，已确认至少 194,552 个 token，原生为 239,725 个。[首轮报告](/data/lzh/workspace/outputs/theoremos-solver-eval-20261203.eV019Bai/REPORT.md)

用与新六题相同的新版在原六题上从头再跑，复用了首轮的原生结果。新版通过 5/6，总用时 333.106 秒，相比旧版缩短 51.928 秒。布尔逻辑和整数区间两题零模型请求通过。递归数列求和题再次超时，裁判在保存的候选中复现了失败的 Lean 重写步骤。原生在这道题上用时 83.816 秒。新版的 22 次模型请求收到 21 份回执，已知至少消耗 162,250 个 token。[逐题数据](/data/lzh/workspace/outputs/theoremos-six-case-ablation-20261203.ti19x7ku/comparison.json)

两组十二道题里，固定策略命中的五道题在 TheoremOS 上合计用时 10.445 秒，原生用时 83.013 秒。这五道题按实际命中选取，命中比例随题目构成变化。若从求解器启动计至公共裁判写出结果，新六题的累计用时为 TheoremOS 105.369 秒、原生 135.296 秒，原六题复跑为 339.119 秒、207.557 秒。该补充计时使用原始裁判回执的文件写入时间。[计时明细](/data/lzh/workspace/outputs/theoremos-holdout-solver-20261203.jzeJpeGM/independent-verdict-timings.json)

用于计时的构建清单 SHA256 为 `789346646fb9750374ccdc1fe2485a93e1566b9e62444629484d06328e0eb74f`。冻结后主工作区补充了对核验器清理错误的处理。该修正经过测试和单独构建，模型对照使用冻结版本。[评测源码摘要](/data/lzh/workspace/outputs/theoremos-holdout-solver-20261203.jzeJpeGM/candidate-provenance.json) · [最终构建](/data/lzh/workspace/outputs/theoremos-holdout-solver-20261203.jzeJpeGM/final-source/build.log)
