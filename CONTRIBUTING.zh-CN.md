# 参与 TheoremOS 开发

[English](CONTRIBUTING.md) · 简体中文

第一次运行 TheoremOS，请从[中文 README](README.zh-CN.md) 开始。要修改项目，可以先在下表找到负责这部分行为的代码，再按改动范围验证。各子系统的说明见[文档索引](docs/README.md)，运行时边界见 [AGENTS.md](AGENTS.md)。

## 准备开发环境

以下命令从仓库根目录运行。项目固定使用 Bun 1.4.0，CI 同时使用 Node.js 22。

```bash
bun install --frozen-lockfile
```

需要验证真实证明时，再安装 Lean。Linux x86_64 和 aarch64 可用 [install-elan.sh](scripts/install-elan.sh) 安装指定版本的 elan；该脚本不安装默认工具链，Lean 版本应与所查项目或测试夹具保持一致。验证本地改动无需模型密钥，也不应调用真实模型或改全局 Codex 配置。

## 从哪里改起

| 要改的部分 | 入口 |
| --- | --- |
| CLI 与证明运行 | [CLI 入口](bin/math.ts)、[求解器](src/solver/)。从 [run.ts](src/solver/run.ts) 看运行生命周期，从 [evaluation.ts](src/solver/evaluation.ts) 看最终验收。 |
| 数学服务与模型连接 | [src/math/](src/math/) 负责形式化、检索和检查；[src/runtime/](src/runtime/) 连接模型。 |
| 网页工作台 | [apps/web/](apps/web/) 包含可选服务及其客户端。CLI 和数学服务必须能独立运行。 |
| 官网 | 源码在 [docs/web/](docs/web/)，构建产物在 `out/site/`，截图工具在 [scripts/capture/](scripts/capture/)。 |
| 测试 | [tests/](tests/) 是 Vitest 测试；[scripts/e2e/](scripts/e2e/) 是浏览器测试及共用模块。 |
| 研究与证明工具 | [skills/](skills/) 存放固定的研究指令，[resources/](resources/) 存放证明环境和数学库输入，[research/](research/) 存放研究协议和决策。[examples/](examples/) 里有运行实例与基准适配。 |

## 怎样验证改动

合并到 `main` 前必须通过 GitHub Actions 的三项检查：`verify`（含类型检查与 CLI 构建）、`verify-solver (4.34.1)` 和 `verify-solver (4.36.0)`（原生 Lean 测试）。修改必需作业名称或 Lean 版本矩阵时，请同步更新 [main 的分支规则](https://github.com/HuggingMath/theorem-os/rules?ref=refs%2Fheads%2Fmain)。

开发时先跑就近的测试，例如 `bunx vitest run tests/webFonts.test.ts`。提交代码前运行：

```bash
bun run check
```

这条命令检查主要指南中的本地 Markdown 文件链接、代码格式以及 CLI、工作台和官网的类型，再运行 Vitest。只改文档时运行 `bun run check:docs`；在命令后追加 Markdown 文件路径可单独检查该页。它不检查外部网址或章节锚点。需要自动格式化时，运行 `bun run format`；[package.json](package.json) 列出处理范围，[Prettier 配置](.prettierrc.json) 定义格式。构建、依赖真实 Lean 的专项检查和浏览器测试另有入口：

| 改动范围 | 额外验证 |
| --- | --- |
| CLI 或求解运行时边界 | 运行受影响的测试，并执行 `bun run build` 构建独立 CLI。 |
| 依赖真实 Lean 的求解可靠性 | `bun run test:solver-reliability`。Lean 版本和 Linux 隔离环境要求见 [CI](.github/workflows/verify.yml) 中的 **verify-solver** 作业。 |
| 网页工作台行为 | 用 `bun run build:web` 构建，再跑对应的 Playwright 场景，例如 `bun run test:web-login`。缺少浏览器时运行 `bunx playwright install chromium`。 |
| 官网 | 用 `bun run build:site` 构建。预览和截图见[官网开发说明](docs/website.md)。 |

CI 会选跑 Vitest 测试，构建项目，并检查原生 Lean 和浏览器场景。扩展浏览器测试在手动触发或上游工作流要求全量检查时运行。新增浏览器测试放在 [scripts/e2e/](scripts/e2e/)，复用其中的公共模块，并在 [package.json](package.json) 中添加对应的测试命令。

## 哪些文件需要原样保留

- 保留公开归档的路径和文件内容：`accepted/`、`submitted/`、`in-progress/`、`results/`、`theoremos-review/`。已有证明、研究笔记和运行记录是历史证据；历史文档中的路径和版本号也应保留原貌。
- 格式化跳过 `tests/fixtures/`、`docs/assets/` 和 `examples/knowledge-reuse/` 中的证据。[忽略清单](.prettierignore) 也排除了生成的源码和按字节比对的 CSS。
- 冻结的库检索数据由 [generate-web-library-search.ts](scripts/generate-web-library-search.ts) 生成。[app.css](apps/web/client/app.css) 中的字体声明由 [webFonts.test.ts](tests/webFonts.test.ts) 比对。修改空白工作台标题时，同步更新 [subset-workbench-heading.py](scripts/subset-workbench-heading.py) 的字表，用 FontTools 和 Brotli 重新生成字体，然后构建工作台并在页面上确认标题。自动库宿主回放见[宿主配置说明](docs/LIBRARY-HOST-CONFIG.md)。
- 保留 [web-scenario.ts](scripts/web-scenario.ts) 和 [web-ui-controls.ts](scripts/web-ui-controls.ts) 两个兼容入口；归档中的[复现脚本](theoremos-review/web-main/reproduce.ts) 仍从这些路径导入。

做维护时，先在隔离环境复现，再修正通用机制。未经明确授权，不得直接指导正在求解的研究者、改证明与责任分配、改进度或替题目提交。不要将凭据放进提交。

## 安全问题与升级

发现疑似漏洞时，请按[安全问题报告说明](SECURITY.md#私下报告安全问题)私下联系。

升级前，可在 [GitHub Releases](https://github.com/HuggingMath/theorem-os/releases) 查看已发布的标签版本。[v0.1.0 版本说明](docs/releases/v0.1.0.md) 介绍了研究预览版的适用范围，以及项目更名后仍可使用的 CLI 命令。升级工作台时，可在[按日期归档的发布记录](docs/releases/)中查找对应构建。
