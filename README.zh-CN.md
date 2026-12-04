# TheoremOS

Rust 首版面向 Linux 命令行，支持单人求解、在线组队、Lean 独立验收、续跑和手动选用库包。浏览器工作台后置。参见 [Rust CLI 快速开始](docs/rust-migration.md)。

[English](README.md) · 简体中文

TheoremOS 是[西湖大学 WestlakeNLP 实验室](https://westlakenlp.com/)开发的 Lean 4 数学研究工作台。你可以输入一道数学题，核对形式化后的题意，再交给单个 Agent 或研究团队写证明。每次运行保留源码、尝试记录和 Lean 诊断；宿主重新检查完整原题后，才把证明记为通过。

[打开工作台](https://app.theoremos.top/) · [浏览证明档案](https://theoremos.top/archive.html) · [文档导航](docs/README.md) · [贡献指南](CONTRIBUTING.zh-CN.md) · [在 GitHub 收藏](https://github.com/HuggingMath/theorem-os-harness)

<a id="demo-video"></a>

[![TheoremOS 网页工作台的题目输入与研究配置](docs/assets/workbench-desktop.png)](https://app.theoremos.top/)

[一分钟演示视频](https://github.com/user-attachments/assets/57562769-aa15-474c-87ff-73265f097ec8) · [本地部署工作台](docs/web-workbench.md) · [申请在线访问](https://github.com/HuggingMath/TheoremOS/issues/new?template=early-access.yml)

## 快速开始

先在本机验证一个小证明。这个例子不需要模型密钥，也不下载 Mathlib。需要 Linux、Rust 1.95 或更新版本、Git、能创建用户命名空间的 Bubblewrap，以及 Elan。

```bash
cargo build --locked --release -p theorem-os --bins
elan toolchain install leanprover/lean4:v4.36.0
./target/release/theorem-os doctor --lean-only

# 选择仓库外尚未使用的目录。
export THEOREMOS_REPLAY="$PWD/../theorem-os-runs/first-replay"
./target/release/theorem-os example replay --dir "$THEOREMOS_REPLAY"
./target/release/theorem-os inspect --run "$THEOREMOS_REPLAY/result.json"
```

第一次尝试在 `0 + n = n` 处被 Lean 拒绝。第二次用 `Nat.zero_add` 修复，两个目标都通过。成功时状态为 `evaluated_passed`，本地验收标为 `official: false`。两次候选都由示例提供（`modelInvoked: false`）。要把自己的题交给单个 Agent 或研究团队，接着看 [Rust CLI 指南](docs/rust-migration.md)。

## 按任务找入口

| 要做的事 | 从这里开始 |
| --- | --- |
| 提交题目、读诊断、恢复运行 | [CLI 指南](docs/usage.md) · [网页工作台](docs/web-workbench.md) |
| 在证明前核对形式化题意 | [形式化流程](docs/formalization.md) · [题意保持](docs/formalization-fidelity.md) |
| 阅读求解器代码 | [运行入口](src/solver/run.ts) · [研究团队](src/solver/agentTeam.ts) · [最终验收](src/solver/evaluation.ts) |
| 替换研究策略、复验基准 | [M1–M5 模块接口](docs/solver-modules.md) · [示例索引](examples/README.md) |
| 修改代码并运行检查 | [贡献指南](CONTRIBUTING.zh-CN.md) · [CI 工作流](.github/workflows/verify.yml) |

## 证明记录

| 成果 | 验证口径 |
| --- | --- |
| [Lean-Eval](accepted/README.md) | 十份历史提交有官方通过回执；索引列出每份证明的来源系统和对应的官方回复。想自己验证一份，可按[复验指南](examples/dimitrov/README.md)检查 Dimitrov 下界证明，无需模型密钥。 |
| [IMO 2026](examples/imo2026/RESULTS.md) | TheoremOS + GPT-5.6 在六道形式化题目的 15 个目标上通过本地 Lean 验收。逐题报告给出证明来源和计时口径。 |
| [公开证明档案](https://theoremos.top/archive.html) | 可浏览 OpenAI Math 研究轨迹和本地检查结果；[仓库内的证据包](results/openai-math/README.md)保留了具体目标与来源。 |

这些是固定题面上的历史成果。本地验收与官方托管通过分别记录；选出的成功轨迹不能用来估算当前求解器的成功率。

本项目自有代码使用 [AGPL-3.0-only](LICENSE) 许可证。第三方软件及题目来源见 [NOTICE](NOTICE)；引用项目请参照 [CITATION.cff](CITATION.cff) 并注明版本。
