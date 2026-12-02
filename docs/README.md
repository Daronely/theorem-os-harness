# TheoremOS 文档导航

[项目首页](../README.zh-CN.md) · [示例索引](../examples/README.md) · [贡献指南](../CONTRIBUTING.zh-CN.md)

## 使用 TheoremOS

| 目标 | 阅读顺序 |
| --- | --- |
| 第一次跑通验证 | 从[小题回放](../examples/getting-started/README.md)开始。在本机看 Lean 拒绝错误候选，再接受修复后的证明，无需模型密钥。 |
| 提交自己的题目 | [网页工作台](web-workbench.md)介绍题目输入和运行配置；用命令行则从 [CLI 指南](usage.md)开始。 |
| 把题目写成 Lean，或把证明讲给人听 | [形式化](formalization.md)与[题意保持](formalization-fidelity.md)说明如何确认原题；[非形式化讲解](informalization.md)处理相反的方向。 |
| 继续研究或复用已有结果 | [研究空间](research-space.md)管理课题与成果；[定理知识库](theorem-knowledge.md)查已验证声明；[运行恢复](recovery.md)说明要保留哪些材料。 |
| 部署工作台 | 先看[工作台部署](web-workbench.md)，再看[运维、备份与恢复](web-operations.md)。 |

## 理解和修改运行时

从 [CLI 入口](../bin/math.ts) 到[求解器](../src/solver/run.ts)：[研究会话](../src/solver/research.ts)负责执行和恢复，[团队接口](../src/solver/agentTeam.ts)把任务和交付关联到隔离工作区。运行过程写入 [S1 档案](../src/solver/archive.ts)，候选交由 [S3 验收器](../src/solver/evaluation.ts)复查完整原题。可选的 [Web 服务](../apps/web/)调用同一运行时。

| 修改方向 | 对应文档 |
| --- | --- |
| 研究策略、分工与上下文 | [M1–M5 的职责](solver-modules.md) · [当前团队协议](codex-skill-runtime.md) · [替换组件示例](../examples/components/README.md) |
| 数学库与检索 | [库目录和版本](library-catalog.md) · [宿主配置](LIBRARY-HOST-CONFIG.md) · [可调用的数学工具](math-tools/README.md) |
| 工作台和官网 | [工作台](web-workbench.md) · [官网构建与截图维护](website.md) |
| 本地开发与测试 | [贡献指南](../CONTRIBUTING.zh-CN.md)列出代码目录、检查命令，以及要保持原样的文件。 |

## 查证明和实验依据

- [Lean-Eval 官方回执](../accepted/README.md)与[后续提交材料](../submitted/README.md)可按题追溯源码和验收回复。
- [IMO 2026 逐题结果](../examples/imo2026/RESULTS.md)和 [OpenAI Math 证据包](../results/openai-math/README.md)给出本地验收记录和计数口径。
- [示例与基准索引](../examples/README.md)区分可以直接回放的例子、基准适配和历史实验。[进行中的历史快照](../in-progress/README.md)不代表整题已通过。

## 查设计和历史

现行研究约定见[研究协议](../research/PROTOCOL.md)与[决策记录](../research/decisions/)。想了解某次改动发生的背景，可按记录类型查：

| 记录 | 保存的内容 |
| --- | --- |
| [版本与发布](releases/) | 版本说明与带日期的发布记录；[工作台发布状态](web-release-status.md)列出相应的验收信息。 |
| [历史记录](history/README.md) | 过往设计审查、功能盘点、前端与研究修复轮次。 |
| [执行记录](execution/) · [维护记录](maintenance/) | 分阶段实验、工作树整理与历史提交处置。 |

历史文档里的路径、版本和部署状态对应记录当日。当前源码的环境准备与启动命令以使用指南为准。
