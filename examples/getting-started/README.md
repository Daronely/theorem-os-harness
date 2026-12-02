# 跑通第一个例子

[English](README.en.md) · 简体中文

这个例子证明两件小事：自然数加上零不变，零加上自然数也不变。
只使用 Lean 标准库，不下载 Mathlib，也不需要 FUSE。

可以先回放预设的证明尝试，看看 TheoremOS 如何检查失败、接收修复并验收结果；
准备好模型后，再让 Agent 从未完成的证明开始求解。

## 准备工具

在 Linux 上安装 Git、Bun 1.4.0（仓库固定版本）、Node.js 22+、Python 3、util-linux 和 Bubblewrap。
宿主需要允许 Bubblewrap 创建用户命名空间。
安装 Elan 后，准备示例固定的编译器：

```bash
elan toolchain install leanprover/lean4:v4.36.0
```

从项目根目录执行 `bun install --frozen-lockfile`。配置了数学环境文件时，
其中的 `PATH`、`ELAN_HOME` 和 `LEAN_SYSROOT` 也需要对应这一版本；
可以为示例使用单独的环境文件，保留已有实验配置。

## 先看一次回放

选择一个仓库外的新目录：

```bash
export THEOREMOS_REPLAY="$PWD/../theorem-os-runs/first-replay"
bun run math doctor --lean-only
bun run math example replay --dir "$THEOREMOS_REPLAY"
```

此处尚未给 `doctor` 指定项目，出现 `No project selected` 提示是预期行为；若有检查失败，请先按提示修复。

这条命令会构建并固定运行时、准备题目，然后提交两个预设候选：

1. 两个目标都尝试 `rfl`，第二个目标应被 Lean 拒绝。
2. 用 `Nat.zero_add` 修复第二个目标，再检查并集成完整证明。

检查在当前主机上真实运行，最终验收沿用普通求解器的独立 Lean 检查。
回放不会连接模型服务，候选是事先写好的；它展示检查流程，不代表模型解题能力。
只有最终状态为 `evaluated_passed`，才表示本次主机上的验收通过。

```bash
bun run math inspect --run "$THEOREMOS_REPLAY/result.json"
```

`inspect` 只读取已存结果，不会重跑 Lean。报告里显示的模型名是配置值；是否真的调用模型，以 `summary.json` 中的 `modelInvoked` 为准。

## 再让 Agent 自己证明

先安装 Codex CLI，并选用自己已认证的 Codex 配置目录。把下面两个示例值换成你的目录和服务商支持的模型名。未设置 `CODEX_HOME` 时，CLI 会查找 `~/.config/deepscientist/math-sol-codex`；仓库不包含该目录的凭据。若 `codex` 不在 PATH 中，可设置 `DEEPSCIENTIST_MATH_CODEX_EXECUTABLE` 为可执行文件的绝对路径，供预检和求解使用。

```bash
export CODEX_HOME="/path/to/your/authenticated/codex-profile"
export THEOREMOS_MODEL="your-provider-model-id"
export THEOREMOS_CASE="$PWD/../theorem-os-runs/first-model-run"

bun run math doctor
bun run math example prepare --dir "$THEOREMOS_CASE" \
  --model "$THEOREMOS_MODEL" --effort high \
  --max-turns 3 --max-total-tokens 12000 --no-explanations
bun run math doctor --project "$THEOREMOS_CASE/workspace/generated/addition"
bun run math example check --dir "$THEOREMOS_CASE"
```

以上命令只准备和检查环境，不调用模型。预检通过后，执行下面这条命令才会开始模型求解，费用按服务商规则计算：

```bash
bun run math example resume --dir "$THEOREMOS_CASE"
```

这次求解最多调度 3 轮。服务商报告的累计用量达到 12000 token 后，不再开启新轮次；正在执行的一轮仍可能超出该数值。示例没有时间上限。`--no-explanations` 跳过验收通过后的模型讲解；启用讲解时，其用量不计入求解预算。

示例默认使用单 Agent、`deepseek-flash` 和 `high`。轮数或 token 限额设为 `0` 或省略时，该项不限；省略 `--no-explanations` 时会自动讲解。在 `prepare` 阶段选定这些配置。中断后使用原目录重复 `resume`，会沿用相同的模型、限额与累计用量。

## 文件与结果

| 文件 | 内容 |
| --- | --- |
| `workspace/generated/addition/Submission.lean` | 题目和最终集成的证明 |
| `case.json` | 固定构建与运行方式 |
| `result.json` | 最终验收状态，以及 `example.source` 标注的候选来源 |
| `summary.json` | 本次执行摘要，注明预设回放或模型运行 |
| `result.json.runtime/` | 会话状态、候选、检查反馈和可恢复记录 |

`prepared` 只表示预检完成；报错、超时和未完成都不会算作证明成功。
这是教学题，使用本地验收，记录为 `official: false`。
运行真实公开题目可以继续看 [IMO2026 示例](../imo2026/README.md)；
想改研究方法，可以继续看[组件示例](../components/README.md)。
