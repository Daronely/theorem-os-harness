# TheoremOS 运行指南

[返回 README](../README.md) · [组件替换示例](../examples/components/README.md)

这里介绍如何准备题目、配置环境、运行原生团队、审核首轮路线和读取历史档案。第一次使用可以先跑[小题示例](../examples/getting-started/README.md)，再尝试 [IMO2026 Q1](../examples/imo2026/README.md)。

## 环境诊断与小题示例

第一次使用可以先运行只依赖 Lean 标准库的[小题示例](../examples/getting-started/README.md)，
再准备 Mathlib 和公开题目。诊断命令会检查本地工具、所选 provider 的认证配置、Bubblewrap 权限，以及指定项目的编译器和依赖：

```bash
bun run math doctor
bun run math doctor --network
bun run math doctor --project /absolute/path/to/lean-project
bun run math doctor --lean-only --json
```

`--lean-only` 跳过 Codex 检查，适合预设回放。`--network` 可额外检查 provider 的 HTTP 连通性，
不携带认证信息，也不发起推理。自定义 provider 检查配置的环境变量或认证命令，不要求 OpenAI 登录。
默认诊断不会连接模型服务；凭据存在和网络可达都不能保证模型访问权限。
必需项失败时退出码为 1；警告仍需按具体题目的要求处理。FUSE 工具只在使用外部依赖时需要，
能打开设备也不等于实际挂载一定成功，完整运行条件继续由启动预检确认。

## 手动准备与运行

### 1. 准备环境并构建

| 依赖 | 要求 |
| --- | --- |
| 系统与基础工具 | Linux、Git、Node.js 22+、Bun 1.2+、`/usr/bin/python3` |
| 模型运行时 | 已安装并完成认证的 Codex CLI，且所选模型在当前 provider 中可用 |
| 证明工具链 | Elan、与题目 `lean-toolchain` 匹配的 Lean，以及对应版本的 Mathlib/Lake 依赖 |
| 验证环境 | Bubblewrap（`bwrap`）；只读依赖环境还需要 `squashfuse` 或 `snapfuse`、`fusermount3` 或 `fusermount`、`mksquashfs`，以及可用的 FUSE 挂载权限 |

```bash
git clone https://github.com/HuggingMath/theorem-os.git
cd theorem-os
bun install --frozen-lockfile
bun run build
```

构建生成 `out/main/math-solver.js`，并将 Lean 检查、检索等 CLI 与 Web 共用的 Agent 工具打包到 `out/main/agent-tools/`。运行时传入构建输出中 `buildManifestRef` 对应的绝对路径。清单按哈希校验源码、求解器和工具，修改运行时代码后需重新构建。

CLI 默认使用 `~/.config/deepscientist/math-sol-codex` 中的 Codex profile，通过本地 Sub2API 网关 `http://127.0.0.1:8080/v1` 调用模型。`run` 的默认模型为 `deepseek-flash`，新运行的默认推理强度为 `high`。本机 profile 的认证命令按需读取已有部署的 Westlake 号池密钥，无需复制密钥或手动 export。也可通过 `CODEX_HOME` 指向其他已有 profile。

在历史版本中重跑使用 `compare --provider sub2api` 或 `sample-putnam` 的实验时，通过 `SUB2API_WESTLAKE_API_KEY` 提供认证。密钥不会写入实验 profile 或数学工具环境文件。

项目原名 DeepScientist Math。CLI 入口为 `theorem-os`，同时保留 `deepscientist-math` 别名与 `bun run math`；已有环境变量、默认配置路径和运行档案格式继续兼容。

### 2. 准备一道公开题目

以下示例使用 IMO2026 Q3，将题目仓库、求解工作区和结果放在项目目录之外：

```bash
export MATH_RUN_ROOT="$PWD/../theorem-os-runs/imo-q3"
mkdir -p "$MATH_RUN_ROOT"

git clone https://github.com/humanfia/imo2026.git "$MATH_RUN_ROOT/benchmark"
git -C "$MATH_RUN_ROOT/benchmark" checkout --detach 834c01f2ecac89b648759b1c95bc6180b0ede149

bun run math bootstrap-imo \
  --repo "$MATH_RUN_ROOT/benchmark" \
  --problem imo2026_q3 \
  --workspace "$MATH_RUN_ROOT/workspace"
```

适配器从固定提交读取公开题目，生成 `Submission.lean`、题目契约与 `active-problem.json`。`--workspace` 必须是新的空目录；支持 `imo2026_q1` 至 `imo2026_q6`。

为生成的 Lean 项目准备依赖。已有兼容缓存时可按[环境配置](#环境配置)指定，否则可在宿主上下载对应依赖与预编译缓存：

```bash
(
  cd "$MATH_RUN_ROOT/workspace/generated/imo2026_q3"
  lake exe cache get
)
```

创建给求解器的任务说明；具体 Lean 声明由题目契约提供：

```bash
cat > "$MATH_RUN_ROOT/task.md" <<'TASK'
Prove every target in the frozen IMO2026 Q3 statement.
Preserve the original declarations, definitions, and protected files.
Write complete Lean proofs in Submission.lean and repair them using compiler feedback.
TASK
```

### 3. 开始求解

将 `MATH_BUILD_MANIFEST` 替换为第 1 步输出的 `buildManifestRef`：

```bash
export MATH_BUILD_MANIFEST="/absolute/path/to/manifest.json"

bun run math run \
  --build-manifest "$MATH_BUILD_MANIFEST" \
  --workspace "$MATH_RUN_ROOT/workspace" \
  --task-file "$MATH_RUN_ROOT/task.md" \
  --agent-team 4 \
  --output "$MATH_RUN_ROOT/result.json"
```

新建 Codex 运行默认使用标准 Codex 的原生团队，最多四人（含 Lead）。每题只有一个工作目录。Lead 按文件分配写入责任，成员就地编辑和运行 Lean。整队停止后，宿主冻结源码并独立验收全部原始目标。设置 `--plan-approval` 可在开工前审批 Lead 提交的路线。CLI 默认不限制解题时间、模型调度次数和 token 用量。需要限制时，可设置 `--max-run-seconds`、`--max-turns` 或 `--max-total-tokens`。Web worker 会传入该次运行的预算。运行向标准输出发送 JSON 进度事件，并将结果写入 `result.json`。

首次配置环境时，可在上述命令末尾加 `--startup-only`，只检查准备条件，不调用模型。预检会创建运行状态；之后使用相同参数加 `--resume` 开始求解。

### 4. 恢复运行

```bash
bun run math run \
  --build-manifest "$MATH_BUILD_MANIFEST" \
  --workspace "$MATH_RUN_ROOT/workspace" \
  --task-file "$MATH_RUN_ROOT/task.md" \
  --output "$MATH_RUN_ROOT/result.json" \
  --resume
```

恢复时使用原有题目、构建、环境、模型和 Agent 数量。宿主校验运行身份，并重新验证已有证明；会话、失败记录和累计用量保留在运行档案中。

新版的 `--resume` 适用于单人运行和 Codex 原生团队。旧固定任务图、`host-tools` 团队和宿主只读调查可用 `inspect` 查看。若要续跑同一旧任务，请从它原来固定的 TheoremOS 版本，用相同的构建清单、工作区、任务文件和结果路径运行上面的命令。Web 旧任务的续跑也需要对应旧版本的服务和 Worker。

要在新版以旧资料开始一次独立研究，可用 `--continuation-manifest FILE` 显式附加历史证明、笔记或诊断。任务文件继续逐字作为必需题面，宿主不会按 Markdown 标题拆分或删除文字。

```json
{
  "schema": "theorem-os.continuation-input.v1",
  "taskDigest": "TASK_FILE_SHA256",
  "problemReceiptDigest": "FROZEN_PROBLEM_RECEIPT_DIGEST",
  "attachments": [{
    "id": "old-notes",
    "kind": "research-notes",
    "path": "previous/RESEARCH.md",
    "bytes": 39133,
    "sha256": "ATTACHMENT_SHA256",
    "provenance": { "evidence": "recorded-not-replayed", "source": "previous run" }
  }]
}
```

摘要需替换为真实的 64 位十六进制值，字节数也须精确匹配。`taskDigest` 为完整任务文件的 SHA-256，`problemReceiptDigest` 为 `readSolverProblem` 返回的固定题目收据摘要；附件路径相对清单目录解析。`kind` 支持 `proof-source`、`research-notes`、`diagnostics`、`reference`，`provenance` 可省略，缺省按未验证材料处理。`reference` 用于论文、讲义或书籍章节等参考文本，须事先转成 UTF-8 纯文本（PDF 先用 `pdftotext` 等工具转换）；单个附件不超过 16 MB，全部附件合计不超过 64 MB。

宿主验证完整 UTF-8 文件并生成只读快照，工人从各自项目的 `.lake/continuation.json` 读取；必需上下文只含附件索引和读取命令。`continuation read --snapshot FILE --sha256 DIGEST --id old-notes --offset 0 --max-bytes 16000` 返回有界 JSON 页，按 `nextOffset` 继续，逐字连接 `text`，偏移单位为 UTF-16 code unit。历史检查须重新验证，附件不改变原题假设或证明验收。

`continuation search --snapshot FILE --sha256 DIGEST --query 'Sylow subgroup' [--kind reference] [--limit 8]` 按段落切分附件（约 1200 字符，单段最长 4000），用 BM25 词法排序，返回命中段落的 `startOffset`/`endOffset`、匹配词和约 400 字符摘录；用 `continuation read --id ID --offset startOffset` 读取原文。词项为小写单词、标识符分段（`Nat.add_zero`、`ContinuousOn`）和汉字二元组；`--kind` 可重复，缺省搜索全部类型。快照含 `reference` 附件时，Lead 与任务工人的上下文还会自动附上与当前任务最相关的至多 4 段参考文本（可选上下文，预算不足时省略并记入清单）；审阅与组装不附加。排序和摘录只是阅读线索，不构成证明或前提。

恢复时可以省略原清单，继续读取已冻结的快照；显式再次提供清单时必须完全匹配。快照损坏或缺失会拒绝恢复。既有无附件运行不能静默添加附件；需要附加材料时应显式新建运行。盲法声明回译不接收附件。

更换运行时代码或构建时，使用相同 workspace、receipt、task、模型与角色配置，以及新的输出路径，加 `--continuation-source-run` 在一次 CLI 运行中初始化并继续求解：

```bash
bun run math run \
  --workspace "$MATH_RUN_ROOT/workspace" \
  --task-file "$MATH_RUN_ROOT/task.md" \
  --agent-team 4 \
  --output /runs/continued/result.json \
  --build-manifest "$MATH_BUILD_MANIFEST" \
  --continuation-source-run /runs/previous/result.json
```

宿主持有新运行的锁，核对题目、任务摘要、原始源码约束和构建身份。旧运行的规范源码按 commit 固定，旧任务和草稿独立保存为研究资料。宿主为可用的辅助声明生成新的 Lean 收据，再开始新研究。附带的条件性证明和笔记供研究参考。`--prepare-timeout-seconds` 约束准备与初始化阶段。

该入口支持原生团队和单人 Skill 运行，与 `--continuation-manifest` 二选一。加 `--startup-only` 会冻结材料并保存零轮 checkpoint。移除 `--startup-only` 并加 `--resume` 后，宿主核验辅助证明并开始求解。准备过程若中断，可用 `--resume` 继续使用首次冻结的材料。开始求解后，按普通 `--resume` 流程恢复。

也可以保留分步流程：先用新构建执行 `run --startup-only`，再运行独立初始化命令：

```bash
bun run math continuation-seed \
  --source-run /runs/previous/result.json \
  --run /runs/continued/result.json \
  --build-manifest "$MATH_BUILD_MANIFEST" \
  --timeout-seconds 0
```

独立命令只接受零轮、尚未开始求解的预备运行。它在临时环境中核对固定源码，为通过检查的辅助声明保存新的 Lean 收据，并在报告中列出失败项。

初始化成功后，以新预备运行的原参数加 `--resume` 开始求解。中断的初始化可以用相同命令重试，重试复用首次冻结的快照；源运行后来产生的成果不会自动加入该快照。正式切换前应让源运行保存退出，再捕获最终快照。更换构建后直接 `--resume` 旧 checkpoint 仍会被身份校验拒绝。

同一题重新引导、只增加 owned 文件（如 Lean-Eval 的 `--certificate-slots N`、`--theory-modules M`）时，也可以用旧运行作种子：旧 owned 文件及其冻结约束、合同、目标与 trusted 文件必须不变，新仓库可以与旧运行不同。新增文件从新基线开始，旧研究完成记录转为历史并重新开放；规则见 [solver-modules.md](solver-modules.md)。

### 5. 查看研究状态与修改计划

```bash
bun run math inspect --run "$MATH_RUN_ROOT/result.json"
bun run math inspect --run "$MATH_RUN_ROOT/result.json" --batch /path/to/batch.json --format json
bun run math inspect --run "$MATH_RUN_ROOT/result.json" --log /path/to/run.log
bun run math inspect --run "$MATH_RUN_ROOT/result.json" \
  --format plan --output "$MATH_RUN_ROOT/plan.json"
```

报告按路线和任务展示目标、负责人、已存档的证明检查、条件性依赖、声明回译、审阅与卡点。`inspect` 不调用模型或重跑 Lean；JSON 格式可用 `--format json` 导出。运行中尚未生成结果文件时，也可读取同一路径对应的 checkpoint。

`contributionFlow` 串联研究 delivery、handoff alias、逐次决定、精确任务版本、assignment、启动、ready、冻结、检查、集成与消费者引用。`--batch` 只接受唯一匹配当前结果绝对路径的 job，并读取其中的绝对 log 路径；也可用互斥的 `--log` 指定日志。未提供日志时仍展示存档成果，缺失时间保持 `unknown`；冲突记录或重复派发保持 `ambiguous`。不按 worker 相似性或时间接近猜测连接，不将缺失耗时补为零。

日志最多读取首次打开时已存在的 16 MiB 前缀，只解析完整行；无法读取、未绑定本 run、非 JSON 行、截断与尾部半行均在 `artifacts.journal` 中展示。历史 coverage 始终不承诺完整。决定到首次观察启动的耗时要求原 activation、context、相同已接纳 planVersion、精确 task/version 与 assignment/start 顺序；其他旧记录可能仍为未知。检查耗时来自固定 verification 回执，缓存回执早于 ready 时不推算排队耗时。

`artifacts.continuation` 只从当前运行的冻结 snapshot 与 `seed-history` 展示源 run/state/build/commit 身份，不跟随旧 stateFile，也不合并同名任务执行史。消费者的计划依赖、证明引用、声明引用和条件性使用分别展示；模型自报来源单列。所有内容均为 `recorded-not-replayed`，不提供新的 M2/S3 验收。`--format plan` 保持原计划导出路径，不读取日志或续跑附件。

协作报告的 `scheduling` 来自实际调度记录，区分执行、类型预检、停止中、空闲和已停止，并分别统计证明 assignment。`phase` 和上一线程的任务名不再充当活跃并发数。报告是存档观察；是否取得数学进展仍看新的检查收据与研究交付。

`Recorded dispatch waits` 展示实际派发时记录的未选中原因，包括 owner／已保存 assignment 限制、宿主准备、策略未选中和预算门控。JSON 中为 `workers[].dispatchWait`：`recorded` 表示已有历史观察，`stale` 表示记录的计划或任务身份已不匹配，`unknown` 表示未记录。观察和结束时间不等于某个原因的完整持续时间，也不授权派发；旧运行不会通过重跑调度补写原因。实现与离线基线见 [Agensh 吸收计划](agensh-adoption-plan.md)。

报告还会分别记录数学义务闭合、原题前沿变化、替代路线与局部障碍重开。局部阻塞、必需上下文与省略清单、`proofRoutes` 的 AND／OR 规则见[协作路线、上下文与数学进展](cooperative-proof-routes.md)。

启用原生团队路线审批时，用 `inspect --format plan` 读取待审路线和版本，再用 `edit --run RESULT --approve-plan VERSION` 提交批准。旧宿主计划与证明导入记录仍可通过 `inspect --format json` 查看。使用对应历史版本验证和编辑旧任务图（`plan-validate`、`plan-apply`）、导入证明（`import-proof`）或复现固定探路实验（`--portfolio-exploration`）。要把旧研究带入新运行，可以通过 `--continuation-source-run` 附入保存的源码和笔记，由新运行重新检查可用的 Lean 声明。

### 6. 同时求解多道题

分别准备每题的工作区和任务文件，将原有单题命令的完整参数数组保存到各自的 `launch.json`：

```json
{
  "args": ["bun", "/absolute/path/to/theorem-os/out/main/math-solver.js", "--workspace", "/runs/q1/workspace", "--task-file", "/runs/q1/task.md", "--output", "/runs/q1/result.json", "--build-manifest", "/absolute/path/to/manifest.json", "--agent-team", "4"]
}
```

```bash
bun run math batch \
  --launch /runs/q1/launch.json \
  --launch /runs/q2/launch.json \
  --launch /runs/q3/launch.json \
  --concurrency 2 \
  --output /runs/batch.json
```

默认同时运行两题，剩余题目依次补位；每题保留自己的 Agent、预算、检查和最终评测，一题失败不影响其他题。`batch.json` 记录进程状态，每题完整日志写入 `batch.json.logs/`；`completed` 只表示进程正常结束，证明是否通过仍以该题的结果和验收回执为准。

默认不限制空闲时间（`--idle-timeout-seconds 0`）。显式设置后，某题日志连续 N 秒没有增长时会被终止并记为 `stalled`：它不占用并发槽，也不会让批次退出码变为失败，便于无人值守批跑在有限尝试后继续后面的题。模型单轮可能长时间没有输出，阈值应大于最慢的单轮耗时。

启动文件可选 `cwd` 和 `envFile`，路径相对启动文件所在目录解析；默认工作目录为启动文件所在目录，环境继承调用者。需要恢复时在对应题目的参数中添加 `--resume`，并为新批次指定新的 `--output`。Ctrl+C 会通知运行中的求解器保存退出，并停止启动排队题目；30 秒后仍未退出的进程会被强制停止。并发题数与每题 `--agent-team` 一起决定资源占用。

## 协作方式

Codex Lead 通过原生工具派工和通信，并给每个文件指定一名写者。成员在共享工作区保存和检查源码，完成后向 Lead 汇报。宿主负责整个运行的隔离、预算和最终 Lean 验收。旧版逐成员交付与采纳的记录仍可读取。

### 历史宿主调度器

以下固定角色和任务图用于解读已保存的旧运行。续跑、修改任务计划和复现对照实验均使用对应的固定历史版本。

```mermaid
flowchart LR
    P[公开题目与固定环境] --> L[Lead：任务与依赖]
    L --> R[Researcher：引理与路线]
    L --> P[Prover：已明确类型的辅助引理]
    L --> E[Engineer：Lean 证明]
    R --> C[宿主检查与集成]
    P --> C
    E --> C
    C -. 诊断反馈 .-> R
    C -. 诊断反馈 .-> P
    C -. 诊断反馈 .-> E
    C --> V[完整候选的只读审阅]
    V --> A[原题重检与独立评测]
```

Lead 计入 `--workers` 的总人数。默认配置中，Engineer 持续负责原题，Researcher 处理辅助引理、替代路线和关键猜想；超过四人时增加 Prover，专门领取已明确完整 Lean 类型的辅助引理。

| `--workers` | 角色配置 |
| --- | --- |
| `1` | 单 Agent 求解 |
| `2` | Lead + Engineer；Engineer 可兼任研究与审阅 |
| `3` | Lead + Researcher + Engineer |
| `4`（默认） | Lead + 两名 Researcher + Engineer |
| `5`–`8` | Lead + 两名 Researcher + 1–4 名 Prover + Engineer |

任务按依赖就绪异步执行。Lead 按需协调，其余角色在各自隔离工作区执行任务；八人配置最多同时执行七个任务。四人及以下保持每条路线默认最多三个任务；扩展配置默认采用非 Lead 角色的人数作为路线并发容量，显式设置的 `maxConcurrent` 始终优先。多条路线共享 Agent 名额与原题预算，可以分别设置任务、负责人、暂停状态和路线预算。

增加 Prover 需要足够多互相独立、类型已明确且与原目标有关的待证引理。没有合适任务时允许等待，不为占满名额编造证明任务。`--workers`、角色身份和构建版本在准备后冻结；扩容需要创建新运行，不能对已有运行直接修改人数再 `--resume`。

工作契约要求 Lead 在新并行任务的 `objective` 中说明与在途工作的独立范围、具体起步构造或检查，以及交给哪个消费者、如何衔接；形式接口和真实输入仍用现有的 `type`、`dependsOn` 表达。换一个界限或改写同一个未解结论，不足以提供可执行方法。已明确实现方法的辅助引理和衔接步骤应及时成为编写任务，让 Engineer 或其他合格证明者承接；数学方法仍不明确时则交给范围具体的研究任务。有限的目标值范围若仍对无限多个对象全称量化，不能直接当作有限枚举，应先给出有限化或统一证明。

总轮次和运行时间均不限（`--max-turns 0 --max-run-seconds 0`）时，有资格的空闲 Prover、Researcher 或 Engineer 缺少可分配工作，宿主会自动请求 Lead 补充计划，其余长任务继续运行。Prover 仍只领取类型明确的引理，通用角色沿用已有职责、归属与路线门槛。有限轮次或运行时间的求解保留原调度，避免额外的补给占用原题预算。补给按数学义务、已验收源码和完整研究发现去重；普通进度文字、任务从 pending 变为 running、重复收据都不会反复触发。未完成的补给决策可在重启后继续；已经评估过且没有新输入时保持等待。新证明、研究发现或有效计划变更会唤醒调度。

补位请求只有在所请求工人已有独立可分配任务或正在执行有效任务时，才因计划发布而结清；停滞恢复还需新增可执行的类型明确支持任务。相同图、延期决策或普通 checkpoint 不自动结清这些请求。Lead 须先处理未决的研究交接与挑战，再对确实没有独立工作的当前请求明确回复 `no-independent-work` 及具体缺失输入；未考虑的收件箱条目会阻止无工作确认，新证据仍会重新唤醒。恢复旧运行时，没有可执行任务证据的旧 `plan-published` 回执会重新请求一次，明确的无工作决策保留。

Lead 的普通规划和初始规划执行 90 秒后收到保存提醒，120 秒后让出可恢复的调度 checkpoint。有未决交接、挑战、补位或停滞请求时，后续 Lead 调度进入紧凑的协调模式，优先处理当前批的明确决策；提案按依赖顺序、挑战按队列顺序分小批显示，每类通常每批两条、12 KB，超限首条仍完整保留。进入和退出该模式时各切换一次责任线程并保存旧线程草稿；同一模式内不会仅因派发 nonce 改变而重开线程。协调轮次连续没有保存新内容时，切片从 120 秒增为 240、480 秒，避免固定两分钟打断同一个决策。

普通研究任务首次也在 90 秒提醒、120 秒交还控制；同一职责连续没有保存新内容时，下一轮间隔增为 240、480 秒，最长 960 秒。上下文压缩期间暂停这两个计时器，压缩完成后继续剩余工作时间；压缩连续 10 分钟未完成时，保存草稿并从新线程恢复，避免每两分钟中断后反复压缩同一线程。到点后即使没有新内容也会保存并交还控制，不会无限等待产物。新产物、正常完成或职责变化会重置退避间隔。文件内容变化只影响调度，不代表数学进展或证明验收。

宿主确认 writer 停止后才冻结笔记与草稿，保留原线程和 assignment 继续执行；中断无响应时会关闭并等待该会话完成清理。原生调度切片和请求失败保存的草稿都不会累计为研究停滞；明确交付的重复 checkpoint 仍保留原来的暂停与新证据唤醒规则。Prover、原题 Engineer 和独立审阅不使用这个调度时间片。上下文保存请求发出后，worker 先保存笔记、源码草稿并发布已有报告，再向当前 assignment 的 JSONL 最后追加 `kind:"checkpoint"`、本次 `requestId` 与笔记字节的 SHA-256 `notesDigest`，随后停止编辑。宿主按顺序接收前面的报告并校验确认事件，才允许上下文中断和下一轮换线程；仅写笔记不会触发中断。内容未变但仍准确的笔记也能显式确认，确认不代表有新数学成果。有新辅助声明的上下文草稿保留为可检索的 advisory 候选，仍需单独建立类型明确的任务并接受检查。上述机制不减少总 token、总时间或总轮次预算，`0` 仍表示相应求解预算不限。

每次普通 Lead 调度都可通过本次上下文提供的专用 JSONL 文件提前发布一个完整计划。后续计划需携带准确的 `dispatchNonce` 和 `baseVersion`；宿主在同一 checkpoint 保存图、交接决策与发布收据，再唤醒等待者。每个 dispatch 只接纳第一条有效完整事件，过期或重复事件不能覆盖人工修改，普通笔记也不会隐式发布计划。最终明确修改的计划仍走正常校验与交付。

研究交付与在途任务的 `consumerGoalIds` 或直接依赖匹配时，通知会附上简短的发现摘要和剩余义务，供该任务核实和使用。通知沿用交付可见范围，完整内容见 `COOPERATION.json`。

### 辅助引理与条件性检查

条件性检查在临时源码投影中将待证引理转换为显式参数，保留未完成义务；依赖闭合后再组合并检查普通证明。局部引理、研究笔记和审阅意见分别记录，最终验收检查全部原题目标。

有限情形表可写成族任务（`family:{lo,hi,chunk,predicate}`）：宿主把区间拆成可并行派发的成员引理，自己写出按区间二分的族证明，未证成员作为条件检查的显式假设（[规则](solver-modules.md)）。

## 验证与结果

**模型的完成消息是交付信号；证明通过由宿主验证与独立评测决定。**

宿主保护原题声明、已有定义和受保护文件，将检查回执绑定到固定提交、源码摘要和目标声明。全部目标通过 Lean 内核检查后，集成候选，并再次检查原题。

| 题目 / 评测方式 | 最终验收 |
| --- | --- |
| IMO2026 | 集成后对全部目标重新执行宿主 Lean 内核检查，记录 `official: false` |
| Lean-Eval | 执行独立官方比较器，记录比较结果与对应题目身份 |
| `--evaluator-command` | 使用指定命令作为最终评测，记录 `official: false`；它会覆盖默认评测器 |

配置了模型终审时，宿主优先安排未参与该候选证明的同伴，在新会话中做只读审阅。若存活的同伴都参与了证明，宿主使用新会话审阅并标记 `independent: false`。终审期间暂停派发普通研究，在途研究会保存草稿并让出执行位置。候选失效或终审要求修改时，普通研究可继续派发。模型审阅和 Lean 验收分别保存。

| 输出 | 内容 |
| --- | --- |
| `<output>` | 最终结果、评测状态、证明提交、轮次与用量 |
| `<output>.runtime/state.json` | 可恢复状态，包括固定版本、检查反馈和审阅 |
| `<output>.runtime/worktree` | 本次求解的共享工作区 |
| `<output>.runtime/explanations/<language>/*/artifact/` | 每个原始目标的自动讲解 `proof.md` 与审核证据 `informalization.json` |
| 标准输出 | JSON 进度事件 |

最终 `status` 包括 `evaluated_passed`、`evaluated_failed`、`incomplete`、`limit_reached` 和 `runtime_error`；仅做启动预检时为 `prepared`。报告实验结果时，应注明题目版本、预算、评测方式，以及是否从已有成果续跑。

`run` 在独立验收通过后自动生成每个原始目标的自然语言讲解，包括证明引用的项目内引理。它直接冻结已验收的证明与本地导入，自动执行 Lean 提取、逐步写作和两名独立审核者检查；无需先运行 `informalize prepare` 或准备静态题库讲解。`result.explanations` 持续记录各目标的状态、输出目录和 Markdown 路径。默认语言为中文，可用 `--explanation-language en` 改为英文；`--no-explanations` 跳过生成，预设回放始终跳过。

讲解使用求解时的模型配置，单独计算时间和 Token，不消耗求解预算的剩余额度，目前不设默认上限。证明验收结果会先落盘；讲解失败或取消时，`evaluated_passed` 和退出码 0 保留，讲解状态单独报告。以相同参数加 `--resume` 会验证已验收证明未变并恢复讲解断点，不再派发求解轮次；省略语言选项时沿用上次语言。讲解需使用运行时已有的固定 Lean／Mathlib 环境；不支持的历史环境会记录 `informalization_environment_unsupported`，不会改用其他版本。

## 配置与命令

### 常用参数

| 参数 | 默认值 | 作用 |
| --- | --- | --- |
| `--model` | `deepseek-flash` | 所选 provider 提供的模型 ID |
| `--effort` | `high` | 推理强度（Sub2API DeepSeek 支持 low/high/max） |
| `--agent-team` | `4`（Codex） | 原生团队人数上限，含 Lead，支持 2–8 人 |
| `--workers 1` | 无 | 显式启动单人研究。其他后端默认单人 |
| `--plan-approval` | 关闭 | 审批 Lead 的首轮路线后开始证明 |
| `--method` | `direct` | 仅支持 `direct`，保留以兼容已有命令 |
| `--continuation-manifest` | 无 | 新建时绑定显式历史附件；恢复时沿用同一只读快照 |
| `--prepare-timeout-seconds` | `0` | 环境准备与依赖预编译预算 |
| `--max-run-seconds` | `0` | 准备完成后的共享解题时间预算 |
| `--max-turns` | `0` | 宿主派发给 Lead 的轮数，新团队的子代理由 Codex 调度 |
| `--max-total-tokens` | `0` | 全部角色累计的 provider 报告 token 阈值；`0` 不限。达到后停止新模型请求，在途请求仍可完成并产生超额 |
| `--max-turn-seconds` | `0` | 单轮时间限制；停止写入后检查已保存源码 |
| `--proof-timeout-seconds` | `0` | 单次宿主证明检查预算；超时保存可恢复检查点 |
| `--evaluator-timeout-seconds` | `0` | 集成后 Lean 复核与最终评测共享的独立时间预算 |

CLI 先用 `inspect --run RESULT --format plan` 查看待审路线和版本，再用 `edit --run RESULT --approve-plan VERSION` 提交批准。等待批准时暂停解题计时。旧调度器的对照实验使用生成原计划时固定的版本。新版可以读取已有实验报告。

`--prepare-timeout-seconds`、`--max-run-seconds`、`--max-turns`、`--max-turn-seconds`、`--proof-timeout-seconds` 与 `--evaluator-timeout-seconds` 在 CLI 中均默认为 `0`，表示不限。可以分别设置解题、证明检查和最终评测的时限。显式设置证明检查时限后，同一源码、任务和环境的检查超时会保留候选，恢复时逐次延长检查时间，最多 24 小时。

共享团队的有限 token 预算需要可计量的 Responses profile，例如默认 Sub2API 网关或 Web 中继。直接连接的 Responses profile 可用于不限 token 的团队运行，并标记用量不完整。直连 Westlake Chat 可用于单人运行。

`--max-total-tokens` 包含规划、研究、证明和审阅角色，按跨线程累计消费计算；恢复时继续使用历史用量，省略参数时保留已存额度。它依据 provider 的事后通知阻止新请求，不能保证并发在途消费不超过阈值。报告保留超额与用量完整性；有限额度下缺失已执行请求的用量会停止继续派发。旧运行未记录逐轮用量完整性，不能直接当作严格 token 对照。默认不限 token，不为已有长跑增加停止条件。原生 provider 的用量按完整 turn 记账：turn 被 `--max-turn-seconds` 截断时该轮用量记为不完整，有限额度会以 usage-unavailable 停止；需要有限 token 额度时应同时放宽 `--max-turn-seconds`（或设为 0）。

### 环境配置

数学工具配置默认读取 `~/.config/deepscientist-math/math.env`，也可通过 `DEEPSCIENTIST_MATH_ENV_FILE` 指定。该文件保存工具路径与环境设置；Codex 认证由已有 profile 管理。

| 环境变量 / 参数 | 用途 |
| --- | --- |
| `CODEX_HOME` | 指定已有 Codex profile；默认 `~/.config/deepscientist/math-sol-codex` |
| `--codex` | 指定 Codex 可执行文件 |
| `DEEPSCIENTIST_MATH_ENV_FILE` | 指定数学环境文件 |
| `ELAN_HOME` | Elan 安装位置 |
| `DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS` | 可复用的可信 Lean 依赖缓存根目录；多个路径用 `:` 分隔，内容须匹配冻结的 Lake manifest |
| `DEEPSCIENTIST_MATH_SANDBOX_BACKEND` | 选择验证后端，例如 `bwrap`；只读依赖环境使用其文件描述符挂载能力 |
| `DEEPSCIENTIST_LEAN_EVAL_ROOT` | 本地 Lean-Eval 仓库，供对应适配器使用 |
| `DEEPSCIENTIST_MATH_TOOLS_ROOT` | 可选的数学计算工具目录：`manifest.json` 加 `bin/` 包装脚本（CAS、SAT/SMT、ATP、优化等）。追加到 worker PATH 末尾，清单摘要计入环境身份；结果仅作 advisory，见 [solver-modules.md](solver-modules.md) |

使用外部隔离启动器时，按每个子进程的 `DEEPSCIENTIST_MATH_WORKER_ID` 和 `DEEPSCIENTIST_MATH_WORKER_WORKTREE` 绑定工作区与独立会话存储。

### CLI 命令

```bash
bun run math --help
bun run math run --help
bun run math bootstrap-lean-eval --help
```

| 命令 | 用途 |
| --- | --- |
| `build` | 构建求解器与检查 / 检索工具，生成构建清单 |
| `doctor` | 检查工具、登录、沙箱和指定项目环境，支持 JSON 报告 |
| `example` | 准备、回放或求解不依赖 Mathlib 的小型 Lean 题目 |
| `bootstrap-imo` | 从固定公开提交准备 IMO2026 题目 |
| `bootstrap-lean-eval` | 准备 Lean-Eval 题目与评测绑定；`--library-pack PACK` 安装冻结库模块 |
| `first-proof` | 固定第三批 10 题，审核形式化后离线准备，汇总原始目标 S3 证据；见 [First Proof 接入](../examples/first-proof/README.md) |
| `formalize` | 自然语言/TeX → Lean 题面，编译修订、独立回译审核、冻结求解任务；见 [形式化流程](formalization.md) |
| `informalize` | 已编译的 Lean 证明 → 逐步对应 Lean 声明的自然语言证明，宿主校验引用与原文摘录，独立审核查漏步与编造；见 [证明讲解](informalization.md) |
| `library-pack` | 从保存运行抽取已检查的 owned 模块，或从本地上游仓库原样回移文件，生成库包（[规则](solver-modules.md)） |
| `run` | 启动、预检或恢复运行 |
| `inspect` | 查看存档研究报告，导出 JSON 或带版本的路线 |
| `edit` | 批准原生团队发布的首轮路线版本 |
| `compare` | 读取和检查已保存的对照实验报告 |
| `check-lean` | 获取局部诊断、预检闭合类型或具体应用表达式 |
| `continuation` | 按摘要及附件 ID 分页读取冻结的续跑材料 |
| `search-lean` | 用 Lean 声明名、常见定理别名、中英文数学描述或 Lean 目标检索已验证的本地 Lean 包声明 |
| `knowledge` | [导入、搜索和读取历史已检查定理](theorem-knowledge.md)；显式 enrich 补采类型与引用，consumers 回读历史应用链 |
| `freeze-retrieval` | 冻结允许检索的本地源码语料 |
| `summarize` | 汇总保存的实验记录 |

`search-lean --query` 和数学库目录支持直接粘贴单个 Lean 名称，例如 `_root_.Matrix.det_mul` 或 `#check @Set.mem_union`。

`search-lean --goal` 会匹配方向相反的等式和等价命题。结果中的 `"application": "symm"`
表示可尝试用 `exact (定理名 实参).symm`，具体实参和前提由 Lean 检查。

`search-lean` 也会检索与当前 Mathlib 提交和源文件哈希相符的 `@[to_additive]` 生成定理。
这类结果的 `generation.type` 是 Lean 导出的定理类型，`generation.from` 和 `sourceLine` 指向生成它的原声明。
更新 Mathlib 时，用该版本的 Lean 和已编译依赖运行 [导出程序](../scripts/mathematics/exportMathlibAdditive.lean)，再用
`bun scripts/mathematics/packMathlibAdditive.ts WORKSPACE mathlib-additive-types.json src/math/mathlibAdditiveData.json`
重新生成索引。索引数据来自 [Mathlib，Apache 2.0](../third_party/Mathlib-APACHE-2.0.txt)。

例如，检查指定 Lean 文件并设置 90 秒超时：

```bash
bun run math check-lean \
  --workspace "$MATH_RUN_ROOT/workspace/generated/imo2026_q3" \
  --file Submission.lean \
  --timeout-seconds 90
```

`check-lean` 默认超时为 `0`（等待完成），保留失败退出码和最早错误；其诊断仅用于局部修复。

旧任务图的 `proof-search` 与 `research-observe` 依赖固定的 worker assignment。复现实验时使用对应历史运行时。原生团队在同一个工作区运行 Lean 探针，通过 Codex 消息分享诊断，并保存可复查的源码与研究笔记。

数学 worker 的临时目录为工作树根的 `.scratch/tmp`，由 shell 的 `TMPDIR` 指向；`/tmp` 在沙箱内只读。创建探针前运行 `mkdir -p "$TMPDIR"`，并把临时 Lean 文件、备份和诊断输出保存在该目录。宿主检查前会清理 `.scratch`，可复用代码和结论需先保存在根目录 `RESEARCH.md` 或已有的 owned Lean 文件中。

返回的 `firstBlocking` 与 `messages` 来自 Lean JSON 消息，并保留文本兼容路径。摘要不完整时按 `diagnosticArtifacts` 回读绑定源码和环境的捕获材料；`captureComplete: false` 表示超过每流 4 MiB 窗口，`null` 表示完整性未知。

新增闭合类型预检，可在不修改活动源码的固定副本中核对任务接口：

```bash
bun run math check-lean \
  --workspace "$MATH_RUN_ROOT/workspace/generated/imo2026_q3" \
  --file Submission.lean --context Submission.original \
  --type 'forall (n : Nat), n = n'
```

`--context` 指定文件中已有声明，恢复其命名空间和 open 作用域；类型模式要求恰好一个文件。`elaborated` 仅表示闭合类型可展开，不代表有证明、等于原题或已获验收，尚不存在的 helper 也不会自动注入。材料保存在项目 `.lake/type-diagnostics/`，默认不限时。

在同一命令中添加 `--expression 'fun n : Nat => Nat.add_comm n 0'` 可核对具体应用；将上例 `--type` 改为 `'forall (n : Nat), n + 0 = 0 + n'`。表达式必须是无洞、无 sorry 的完整 Lean 项。宿主在证明擦除副本中检查应用，局部声明仍可能是假设，所以这项结果不替代实际证明或原题验收。

对照报告可用 `compare --phase check-report --directory DIR` 只读核对快照；续跑后旧报告标为过期，重新生成会保留 `report.json.history/`。预算等身份改变的续跑即使通过，也不会计入原固定预算对照。

在实验固定的历史版本中，`compare` 和 `sample-putnam` 的 `--phase prepare` 支持 `--knowledge-base FILE`，冻结目录及源码对象，并向每次运行透传同一快照。`--knowledge-mode transfer` 为默认，拒绝可识别的目标题目来源、目标条目和源码声明及同题路线记忆；同题历史恢复显式使用 `--knowledge-mode recovery`。后续 run/report 沿用计划，目录或身份变化不能静默续跑。报告中的 `knowledgeFunnel` 区分检索命中、进入上下文、模型选择、应用检查与原题闭合；旧记录缺失保持未知，观测本身不证明解题收益。完整用法见[定理知识库](theorem-knowledge.md)。

## 架构与开发

运行入口在 [run.ts](../src/solver/run.ts)，会话执行和恢复在 [research.ts](../src/solver/research.ts)，原生团队接入在 [codexSession.ts](../src/runtime/codexSession.ts)。旧团队档案仍可查看。逐成员隔离的 AgentControl 团队请用 `archive/isolated-codex-teams` 分支和原先固定的运行环境续跑。旧任务图实验的契约与验收边界见[解题模块与交接协议](solver-modules.md)。

| 模块 | 职责 | 实现 |
| --- | --- | --- |
| M1 执行 | 在指定隔离工作区执行模型轮次，记录候选与来源 | [execution.ts](../src/solver/modules/execution.ts) |
| M2 证据 | 固定版本、精确声明的 Lean 证据与局部义务检查 | [evidence.ts](../src/solver/modules/evidence.ts)、[cooperativeProof.ts](../src/solver/cooperativeProof.ts) |
| M3 搜索调度 | 原生团队由 Lead 选择路线。旧任务图使用依赖与任务排序策略 | [search.ts](../src/solver/modules/search.ts)、[value.ts](../src/solver/modules/value.ts) |
| M4 上下文 | 完整必需接口、工作契约、未决提案、反馈与省略清单 | [context.ts](../src/solver/modules/context.ts)、[contextCompiler.ts](../src/solver/contextCompiler.ts) |
| M5 职责分配 | 原生团队由 Lead 分派职责。旧任务图匹配工作槽、负责人和路线约束 | [organization.ts](../src/solver/modules/organization.ts) |
| S1 任务与成果档案 | 保存与恢复候选、回执、失败和运行状态 | [archive.ts](../src/solver/archive.ts) |
| S3 环境与评测合同 | 冻结题目，集成后重检并独立评测 | [problem.ts](../src/solver/problem.ts)、[evaluation.ts](../src/solver/evaluation.ts)、[src/math/](../src/math/) |

[index.ts](../src/solver/modules/index.ts) 记录模块契约和版本。宿主继续执行源码边界检查、总预算限制和独立验收。S2 跨任务学习尚未实现。

新运行使用默认调度。Web 收到旧方案中的 `critical-path` 或 `continuation` 时，会按默认调度创建运行，保留原方案的上下文和自定义规则。历史实验记录仍保留原调度、模块版本和用量，可用固定版本[复现](../examples/imo2026/COMPARISON.md)。

Codex stdio 协议适配在 [codexSession.ts](../src/runtime/codexSession.ts)。

<details>
<summary>旧任务图档案中的 Agent 交付协议与提前共享</summary>

agent 的常用协议只有两步：读取任务，写出成果。需要结构化回复时，在 `RESEARCH.md` 中保留一个 `math` JSON 代码块；普通说明可写在代码块外。

| 当前职责 | 需要交付什么 |
|---|---|
| Lead | 普通规划交付 `{"tasks":[...]}`；任务只需 `id`、`kind`、`objective`，形式任务加 `theoremName`，引理加闭合 `type`，有依赖时加 `dependsOn`。协调模式交付绑定当前版本和派发身份的交接、挑战或补位决策，可按提示使用短事件；需要修改任务图时再交付完整计划。 |
| Researcher | `{"summary":"发现、依据与缺口"}`；需要 Lead 决策时加 `needsDecision: true`。 |
| Lean Engineer / 引理证明者 | 保存指定 Lean 证明，写简短笔记后返回，无须填写证明交付 JSON。 |
| Reviewer | `{"verdict":"accepted","summary":"审阅意见与依据"}`，有问题则用 `changes_requested`。 |
| 声明回译 | `{"mathematics":"数学表达、假设及相关定义"}`。 |

`dependsOn` 默认空，`revision` 默认 0；原题目标的 `proofPath` 自动确定，辅助引理在只有一个可写 Lean 文件时也可省略。Lead 的计划仍须恰好覆盖原题目标，并保持依赖无环。任务、版本、环境、检查回执和预算由宿主绑定，无须 agent 重复填写。提示词只说明当前职责；可选字段仍可显式设置。

研究者可用 `lemmaRequests` 提出同路线的新引理，字段与正式 `lemma` 任务一致。宿主校验题目、可写文件、名称和依赖后把提案交给 Lead；采纳后另建证明任务，提案本身不授予通过状态。临时 Lean 探针恢复前，应把完整代码、命名空间、精确声明和预期使用者保存在 `RESEARCH.md` 的 `lean` 代码块中。显式报告本地成功检查可填写 `leanChecks: [{"status":"passed","path":"RESEARCH.md","declarations":["Qualified.name"]}]`；宿主将其绑定到可恢复代码的提交和哈希，仍按待独立检查的候选处理。未完成的形式任务也保留新增辅助声明的材料索引。完整研究笔记和任务图支持最多 1,000,000 字节，提示词的显示截断不会截断存档。

研究及空闲容量探索一旦找到完整类型和具体实现方法，应及时发布提案并请求 Lead 决策，不必等整条路线研究完。提案的 `objective` 说明独立范围、第一步构造或 Lean 实现和预期消费者；`dependsOn` 只列实际使用的类型输入。方法未知时明确报告剩余推理缺口。该工作契约随首次派发和续轮上下文提供，研究职责继续只读，采纳提案仍须另行派发并独立检查。

形式任务已保存辅助代码、主目标仍有数学缺口时，可以提前追加 `{"kind":"research","sources":{"Submission.lean":"完整文件内容","Submission/Helpers.lean":"完整文件内容"},"finding":{...}}`。`sources` 的键须恰好覆盖本题全部可写 `.lean` 文件，值为保存后的完整源码，合计 UTF-8 最多 1,000,000 字节，并与 `commit` 互斥。用本地脚本读取文件并一次追加完整 JSON 行；宿主在独立快照中冻结这些字节，无需工人执行 Git 提交。省略 `sources` 和 `commit` 时仍绑定分工起始源码。当前分工、精确源码对应的 `needsDecision` 缺口会交给 Lead 决策；报告后再改源码须重新报告。辅助代码仍需另建类型明确的任务并通过独立 Lean 检查。

Lead 的完整计划可显式填写 `handoffDecisions: [{"id":"当前派发的交接 ID","status":"adopted"}]`，同时在 `tasks` 中保留精确匹配的引理及其依赖；也可仅加入该引理，由宿主识别采纳。`type` 须逐字复制不可变提案，包括 Lean 记法；若接口需要修正，应说明拒绝理由并重新提交提案。仅需采纳时，可用当前派发提供的简短 `kind:"handoff"` 协议，由宿主生成原提案任务。拒绝或延期仍需具体理由。显式采纳不会代替精确接口、派发身份或 Lean 验收检查。

交付校验失败后，按回执指示修改并在新 finding 中填写 `replacesReceipt`。若这次纠正仍有字段错误，宿主保留经同一分工核对的纠正链；纠正事件成功发布后只解决该链中的错误，不清除无关回执。`mathematicalGap.consumer` 必须引用当前可见的原题 `goal`；`previousDeliveryId` 只能引用 `COOPERATION.json.mathematicalGaps` 中的缺口记录，不能用普通研究交付 ID。没有先前缺口记录时省略该引用，仍须填写 `previousGap`。

计划里启用的 `reviewScope: "final-candidate"` 和兼容的 `independent_candidate_review` 会把各自的问题交给同一个固定候选 Reviewer。它们的结论写入运行的审阅记录。`reviewScope: "feasibility"` 用于独立检查尚未完成的数学路线。普通协作候选通过完整原题检查后直接进入 S3 独立验收。启用计划审批、配置陈述审查、明确安排活跃的最终候选审阅任务，或恢复已记录的候选审阅时，继续走固定候选审阅流程。可恢复的工具调用解析、连接和会话中断最多重试三次，退避 10、20、40 秒；已有源码、笔记和累计用量保留。认证、未知错误及源码归属或冻结声明违规继续明确失败，不自动重试。该局部恢复策略不增加整体求解时限。

声明投影失败会在 `<output>.runtime/statement-diagnostics/` 保存实际投影源码、各最多 1MB 的标准输出和错误输出及题目/提交绑定的清单，异常摘要优先显示首条 Lean 错误。这些含证明擦除占位符的投影仅用于诊断。

需要提前共享时，向提示词指定的分工日志追加一行 `{"summary":"进展或卡点"}`；提前交付证明则先保存源码，追加 `{"kind":"ready","summary":"已保存证明"}`，停止修改并返回。宿主确认 writer 退出后冻结源码，再独立检查、接入和通知，无需工人执行 Git 提交，也无需等待 Lead 或整批任务结束。`COOPERATION.json` 提供只读同伴状态。旧的 `math-plan`、`math-result`、`math-review` 等代码块及带版本字段的 `DELIVERIES.jsonl` 仍可读取，以便已有运行继续恢复。

证明进行中也可向同一分工日志发表完整研究事件：`{"kind":"research","finding":{"summary":"完整论证、精确前提和局部缺口","conclusion":"refuted","needsDecision":true,"evidenceRefs":[],"lemmaRequests":[]}}`。宿主在独立快照中冻结该事件，不修改 worker 的工作文件；每次发表分别保留完整 finding，跨重启去重，并交给 Lead 处理反驳和引理提案。可选 `commit` 指向本次分工种子之后已冻结的支持材料。发表不结束当前证明、不接受定理，也不会仅因反驳结论停放路线。

任务图为空的初始 Lead 还可向提示词指定的独立日志追加一行 `{"kind":"plan","baseVersion":"当前基版本","summary":"路线说明","tasks":[...]}`，提前发布一次完整有效计划并继续研究。其他角色从 canonical 源码开始；普通笔记草稿不会自动发布。必需上下文中的研究反驳须用 `challengeDecisions` 明确修订、附证据反对或说明等待输入，不能由省略字段静默忽略。

后续简短的 `kind:"handoff"` 事件也可携带当前派发的 `challengeDecisions`，无需重写完整任务图；只处理 challenge 时同样可用。可以在同一事件中附上补位及停滞请求的 `assessments`，同时完成收件箱决策和明确的无工作评估。宿主先校验完整批次、派发身份和计划版本，再应用决策；未考虑的新收件箱条目继续阻止无工作确认。旧的仅 handoff 决策仍可读取，并保留未处理的 challenge。

</details>

<details>
<summary>路线管理、人工修改与声明审阅</summary>

形式任务可设 `conditional: true`，基于固定类型的待证引理先构造父证明；检查只在临时投影中添加显式引理参数。条件性成果保留未证义务，依赖闭合后自动组合并重检普通证明。猜想、研究、草图和审阅意见不能授予原题通过状态。

协作运行中可向 `<output>.runtime/edits.jsonl` 追加一行 `{"id":"edit-1","baseVersion":"state.json 中的 cooperation.planVersion","tasks":[完整的新任务表],"groups":[完整的新路线配置]}`。服务校验基准版本、原题覆盖、职责和无环依赖后应用修改，公布受影响的任务并停止相关旧分工；无关工作继续。可以修改引理、路线、负责人、任务暂停状态和路线预算。旧交付保留为历史，不能进入新版证明；审阅对象被修改后须重新审阅。冲突或无效修改写入 `cooperation.edits` 并发出拒绝事件。交付和修改日志只追加，每行以换行结尾；部分写入等待完成，游标随运行恢复。

`cooperation.edits` 分别记录 `received`、`applied`、`rejected`，附收到/应用时间、计划版本和受影响任务；`COOPERATION.json` 展示最近 16 条修改，完整历史保存在 `state.json`。`applied` 表示新计划已建立，证明检查另见 `recheck`：逐任务区分待检查、条件性通过、普通证明通过、失败、移除或被后续修改取代，并链接最近检查的源码提交、环境与 Lean 回执编号。仅调整暂停、负责人或预算时显示 `not-required`。恢复运行先重新验证已有证明；旧检查记录保留为历史，不能据此显示当前检查已通过。收到但未应用的修改可从追加日志继续处理，同一编号只应用一次。声明审阅和原题独立验收仍分别记录。

形式任务可设置 `statementReview: true`，并用 `informalStatement` 写明所需结论、假设和量词。声明固定后即可送审，证明任务可并行继续：先在独立目录和新会话中只依据 Lean 声明及定义回译，再由另一个新会话比较保存的回译与数学原意。回译输入去除原始说明、注释、证明、研究日志和 Git 历史；不发送同伴通知。每阶段均计入原题及路线回合预算。`COOPERATION.json` 并列展示原意和回译，`statementReviews` 保存版本、定义快照、环境标识和审阅结果；定义或任务版本变化会使旧结果作废，纯证明体修改保留声明审阅。恢复时可复用完成的回译，未完成阶段重新开会话。被请求的声明审阅须通过才能最终验收，但不能替代 Lean 证据或完整证明审阅。这是上下文与工作目录隔离，沿用现有 Codex 沙箱权限。

已检查的普通形式任务会保存 Lean 从 elaborated 声明和证明项抽取的项目内实际引用，包括传递使用和隐式实例；`actualReferences` 与计划中的 `dependsOn` 分别展示，绑定源码提交、声明/定义摘要和环境标识。Lead 修改辅助定义时，仅重检引用或上下文变化的已检任务；没有完整引用报告、生成常量无法定位、上下文或环境变化时采用保守检查。声明审阅获得可靠声明引用后，无关定义变化可保留已有审阅。同一运行内修改任务计划时，已集成证明按可靠的实际引用传播失效；未完成任务、条件性证明和引用不完整的任务仍按计划及分工中的依赖保守处理。保留的证明可继续供后续任务使用，证明交付固定记录实际依赖版本及原始提交，受影响的旧交付标为历史。运行恢复会重新验证证明回执，存档中的引用不能授权跳过检查；恢复前修改计划仍先保守处理计划依赖。条件性父证明须在依赖闭合后取得普通证明的实际引用。最终原题检查仍独立执行。

停止后仍可编辑 Lead 的 `RESEARCH.md` 并 `--resume`，沿用相同的依赖更新和重检规则。

计划可增加 `groups`，每组记录 `id`、数学目标 `objective`、`status`（`active` / `paused` / `stopped`）、路线 `revision`，以及可选 `engineerId`、`maxTurns`、`maxConcurrent`。任务用 `groupId` 绑定路线；不配置时使用默认 `main` 组。多个组时成果默认 `sharing: "group"`，跨路线引用需将生产任务标记为 `sharing: "problem"` 并在消费者中写入 `dependsOn`。宿主提供同组任务与已检查共享成果的摘要，附生产者、前提类型、依赖和版本；其他路线的私有辅助源码不进入任务的初始源码。各组共享现有 worker 名额，一条路线的原题节点持续交给指定 Engineer。

`maxTurns` 统计该组 worker 的任务尝试，恢复后累加；`0` 表示不给该组新任务。不设置则只受原题总预算限制。`maxConcurrent` 为正整数，限制该组同时执行的任务，包括提前交付后仍在运行的生产者；实际并发还受可用 Agent 数量限制。四人及以下默认 3，扩展配置默认使用非 Lead 任务角色的人数（八人配置为 7）。Lead、最终审阅和通知引入的模型用量仍计入原题总预算。暂停、停止或预算耗尽保留已有成果，并允许无关路线继续；运行中追加修改，或停止后改计划并 `--resume`，可恢复路线或追加预算。修改路线目标或 `revision` 会更新该组任务及跨组依赖者；调整状态或预算保留数学成果。

</details>

### 参与开发

欢迎提交问题复现、Lean 适配器改进、搜索与协作策略，以及检查与恢复边界的测试。报告问题时，请附上命令、依赖版本、结果状态和相关诊断，并移除认证信息。

首个预览版的范围与限制见 [v0.1.0 发布说明](releases/v0.1.0.md)。

```bash
bun run test
bun run typecheck
bun run build
```

测试使用本地 fixture 与模拟会话，不调用真实模型。修改运行时边界时，运行对应测试并重新构建；研究模块的输出须继续经过宿主最终验收。

