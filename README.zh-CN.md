<div align="center">
  <h1>TheoremOS</h1>
  <p><strong>开源人机协同 Lean 4 数学研究工作台与模块化可编程运行时</strong></p>
  <p>
    由<a href="https://www.westlake.edu.cn/">西湖大学</a> <a href="https://westlakenlp.com/"><strong>WestlakeNLP 实验室</strong></a>开源研发
  </p>
  <p>
    <a href="./README.md" lang="en">English</a> · 简体中文
  </p>
  <p>
    <a href="https://github.com/HuggingMath/theorem-os-harness"><strong>⭐ 点赞收藏</strong></a> ·
    <a href="#demo-video">1 分钟演示</a> ·
    <a href="https://theoremos.top/archive.html">浏览证明档案</a> ·
    <a href="https://app.theoremos.top/">在线工作台</a> ·
    <a href="#快速开始">快速开始</a> ·
    <a href="https://github.com/HuggingMath/theorem-os-harness/releases/tag/rust-cli-v0.1.0">Rust CLI v0.1.0</a> ·
    <a href="./docs/README.md">文档导航</a> ·
    <a href="./CITATION.cff">引用本项目</a>
  </p>
  <p>
    <a href="https://github.com/HuggingMath/theorem-os-harness"><img alt="GitHub stars" src="https://img.shields.io/github/stars/HuggingMath/theorem-os-harness?style=flat&amp;labelColor=292524&amp;color=1e3a5f"></a>
    <a href="https://westlakenlp.com/"><img alt="WestlakeNLP Lab" src="https://img.shields.io/badge/Lab-WestlakeNLP-1e3a5f?style=flat&amp;labelColor=292524"></a>
    <a href="https://github.com/HuggingMath/theorem-os-harness/releases/tag/rust-cli-v0.1.0"><img alt="Rust CLI v0.1.0" src="https://img.shields.io/badge/Rust%20CLI-v0.1.0-57534e?style=flat&amp;labelColor=292524"></a>
    <a href="https://github.com/HuggingMath/theorem-os-harness/actions/workflows/verify.yml"><img alt="Verify TheoremOS CI" src="https://img.shields.io/github/actions/workflow/status/HuggingMath/theorem-os-harness/verify.yml?branch=main&amp;style=flat&amp;labelColor=292524&amp;label=CI"></a>
    <a href="./examples/README.md"><img alt="Lean 4.36.0" src="https://img.shields.io/badge/Lean-4.36.0-2f6f56?style=flat&amp;labelColor=292524"></a>
    <a href="./LICENSE"><img alt="License AGPL-3.0-only" src="https://img.shields.io/badge/license-AGPL--3.0--only-c95633?style=flat&amp;labelColor=292524"></a>
  </p>
  <br>
  <a href="https://app.theoremos.top/">
    <img src="./docs/assets/workbench-desktop.png" alt="TheoremOS 网页工作台的题目输入与研究配置" width="100%">
  </a>
</div>

**TheoremOS** 是西湖大学 **WestlakeNLP 实验室**开源的**人机协同 Lean 4 数学研究工作台与模块化运行底座**（`AGPL-3.0-only`）。你可以输入自然语言、TeX 或 Lean 题目，在启动搜索前先核对形式化题意，再由单个 Agent 或研究团队推进证明、保存每轮源码与 Lean 诊断；最终由宿主环境在洁净 Lean 内核里**零信任重验完整原题**后，才把证明记为通过。

> [!TIP]
> **觉得这个开源研究底座有帮助？** 欢迎点击右上角给 [**HuggingMath/theorem-os-harness**](https://github.com/HuggingMath/theorem-os-harness) 点亮 **⭐ Star**，收藏工作台、CLI 与 M1–M5 更新，并欢迎来 [GitHub Discussions](https://github.com/HuggingMath/theorem-os-harness/discussions) 交流！

---

## 核心验证记录

| 🏆 Lean-Eval 档案（10 份通过） | 📐 IMO 2026：`6/6`（`15/15` 目标） | 🔬 OpenAI Math 研究轨迹 |
| :--- | :--- | :--- |
| 收录 **10 份官方 LeanEval 通过证明**（含*单位猜想*、*Hopf–Rinow 定理*、*Dimitrov 下界*、*向日葵引理改进界*、*Lorentzian 多项式*等）；[`accepted/README.md`](./accepted/README.md) 标明了每份证明的来源系统与官方回复。 | **`TheoremOS + GPT-5.6`** 在 6 道对齐形式化题目的全部 **15 个目标**上通过本地 Lean 内核验收（`official: false`）。逐题源码与计时口径见 [`examples/imo2026/RESULTS.md`](./examples/imo2026/RESULTS.md)。 | **免登录**在[公开证明档案](https://theoremos.top/archive.html)交互浏览 OpenAI Math 轨迹与本地检查结果，或直接查看仓库内 [`results/openai-math/`](./results/openai-math/README.md)。 |

> [!NOTE]
> 以上均为固定题面上的历史成果。本地独立 Lean 内核核验（`official: false`）与官方托管通过（`official: true`）严格区分；选出的成功轨迹不能用来外推当前求解器的通用零样本通过率。

---

## 为什么选择 TheoremOS？（对比纯黑盒大模型证明器）

| 维度 | 传统黑盒自动证明器 | TheoremOS（`HuggingMath/theorem-os-harness`） |
| :--- | :--- | :--- |
| **题面保真度** | 静默形式化；漏掉一个前提条件就把整轮算力全白烧 | 证明前先做[形式化题意核对](./docs/formalization-fidelity.md)，确认无误再开搜 |
| **长证明卡死** | 黑盒循环难介入，停掉就前功尽弃 | 支持**引理路线点拨**、完整保留源码与诊断，并支持**断点续跑** |
| **验收可信度** | 容易被 `sorry`、局部引理或环境漂移蒙混过关 | **零信任宿主终验**（[`evaluation.ts`](./src/solver/evaluation.ts)），洁净重验完整原题 |
| **策略消融实验** | Prompt、检索与调度耦合在一个脚本里难以对比 | 将策略拆分为**可替换 `M1–M5` 接口**（[`solver-modules.md`](./docs/solver-modules.md)），与终验契约物理隔离 |

---

<a id="demo-video"></a>

## 1 分钟官方演示视频

[观看 TheoremOS 1 分钟官方演示视频（1080p）](https://github.com/user-attachments/assets/57562769-aa15-474c-87ff-73265f097ec8) · [本地部署网页工作台](./docs/web-workbench.md) · [申请云端内测访问](https://github.com/HuggingMath/TheoremOS/issues/new?template=early-access.yml)

---

<a id="快速开始"></a>

## 快速开始（从零配置试玩到自部署）

| 你想做什么 | 推荐入口 | 需要准备 |
| :--- | :--- | :--- |
| **1. 浏览器零配置浏览轨迹** | [公开证明档案](https://theoremos.top/archive.html) · [在线工作台](https://app.theoremos.top/) | 浏览器即可（档案页面免登录） |
| **2. 下载预编译 Rust CLI 回放（Linux）** | [`rust-cli-v0.1.0` 发布页](https://github.com/HuggingMath/theorem-os-harness/releases/tag/rust-cli-v0.1.0) · [`migration/rust` 分支](https://github.com/HuggingMath/theorem-os-harness/tree/migration/rust) | x86-64 Linux、Git、Bubblewrap、Lean 4.36.0（无需密钥） |
| **3. 源码运行 5 条命令本地回放** | [下方 5 条命令回放](#5-条命令本地-lean-验收回放无需模型密钥) · [`docs/usage.md`](./docs/usage.md) | Linux、Bun、Git、Bubblewrap（`user_namespaces`）、Elan |
| **4. 本地复现 Dimitrov 下界证明** | [Dimitrov 复验指南](./examples/dimitrov/README.md) | 本地 Lean 4（无需模型密钥） |
| **5. 自部署工作台或替换 `M1–M5` 策略** | [网页工作台部署](./docs/web-workbench.md) · [M1–M5 模块接口](./docs/solver-modules.md) | Linux、Docker Compose + Responses API Key |

### 5 条命令本地 Lean 验收回放（无需模型密钥与 Mathlib）

需要 Linux、Bun、Git、能创建用户命名空间的 Bubblewrap 以及 Elan：

```bash
git clone https://github.com/HuggingMath/theorem-os-harness.git && cd theorem-os-harness
bun install --frozen-lockfile
elan toolchain install leanprover/lean4:v4.36.0
bun run math doctor --lean-only

# 选择仓库外尚未使用的目录。
export THEOREMOS_REPLAY="$PWD/../theorem-os-runs/first-replay"
bun run math example replay --dir "$THEOREMOS_REPLAY"
bun run math inspect --run "$THEOREMOS_REPLAY/result.json"
```

第一次尝试会在 `0 + n = n` 处被 Lean 拒绝；第二次用 `Nat.zero_add` 修复，两个目标全部通过（`evaluated_passed`、`official: false`、`modelInvoked: false`）。要把自己的题交给单个 Agent 或研究团队，请继续看 [CLI 指南](./docs/usage.md)。

<details>
<summary><b>或直接下载预编译 Linux Rust CLI（<code>rust-cli-v0.1.0</code>）体验离线回放</b></summary>

Rust CLI 的实现与构建说明维护在 [`migration/rust` 分支](https://github.com/HuggingMath/theorem-os-harness/tree/migration/rust)（参见 [`docs/rust-migration.md`](./docs/rust-migration.md)）。你也可以直接从 [v0.1.0 Release](https://github.com/HuggingMath/theorem-os-harness/releases/tag/rust-cli-v0.1.0) 下载 x86-64 Linux 二进制运行离线回放：

```sh
sha256sum --check theorem-os-x86_64-linux-gnu-7fca2fe79ab2.tar.gz.sha256
tar -xzf theorem-os-x86_64-linux-gnu-7fca2fe79ab2.tar.gz
./theorem-os-x86_64-linux-gnu-7fca2fe79ab2/bin/theorem-os example replay --dir ./replay
```

</details>

---

## 按任务找入口

| 要做的事 | 从这里开始 |
| :--- | :--- |
| 提交题目、读诊断、恢复运行 | [CLI 指南](./docs/usage.md) · [网页工作台](./docs/web-workbench.md) |
| 在证明前核对形式化题意 | [形式化流程](./docs/formalization.md) · [题意保持](./docs/formalization-fidelity.md) |
| 阅读求解器与终验源码 | [运行入口](./src/solver/run.ts) · [研究编排](./src/solver/research.ts) · [最终验收](./src/solver/evaluation.ts) · [归档](./src/solver/archive.ts) |
| 替换 `M1–M5` 研究策略、复验基准 | [M1–M5 模块接口](./docs/solver-modules.md) · [示例索引](./examples/README.md) |
| 参与贡献、认领 `good first issue` 或跑测试 | [贡献指南](./CONTRIBUTING.zh-CN.md) · [Good First Issues](https://github.com/HuggingMath/theorem-os-harness/labels/good%20first%20issue) · [CI 工作流](./.github/workflows/verify.yml) |

---

## 仓库定位与社区参与

| 仓库 | 定位与内容 | 许可证 |
| :--- | :--- | :--- |
| [**HuggingMath/theorem-os-harness**](https://github.com/HuggingMath/theorem-os-harness)（本仓库） | 开源网页工作台、TypeScript / Rust CLI、`M1–M5` 运行底座、宿主核验与测试 | [`AGPL-3.0-only`](./LICENSE) |
| [**HuggingMath/TheoremOS**](https://github.com/HuggingMath/TheoremOS) | 产品官网（[theoremos.top](https://theoremos.top/)）、公开证明档案与指南 | [Rights reserved](https://github.com/HuggingMath/TheoremOS/blob/main/LICENSE) |

- **⭐ Star 本仓库**（`HuggingMath/theorem-os-harness`）持续追踪工作台、CLI 与 `M1–M5` 更新。
- **💬 欢迎来 Discussions 交流** — 在 [GitHub Discussions](https://github.com/HuggingMath/theorem-os-harness/discussions) 分享你的本地复现、Lean 4 技巧或自定义策略。
- **🤝 欢迎提 PR** — 查看 [`CONTRIBUTING.zh-CN.md`](./CONTRIBUTING.zh-CN.md) 或认领 [`good first issue`](https://github.com/HuggingMath/theorem-os-harness/labels/good%20first%20issue)。

---

## 许可证、致谢与引用

本项目自有代码采用 **[AGPL-3.0-only](./LICENSE)** 许可证。第三方软件及题目来源见 **[NOTICE](./NOTICE)**；引用本项目请参照 **[CITATION.cff](./CITATION.cff)** 并注明所用版本。
