# 开发约定

本文说明仓库的目录分工、常用命令和必须保持原样的内容。产品介绍与快速上手见 [README](README.md)，文档导航见 [docs/README.md](docs/README.md)，运行时边界见 [AGENTS.md](AGENTS.md)。

## 环境

- 包管理与运行：`bun@1.4.0`（`package.json` 的 `packageManager`），安装用 `bun install --frozen-lockfile`。
- 证明检查需要 Lean 工具链，可用 `scripts/install-elan.sh` 安装。
- 编辑器按 `.editorconfig` 统一缩进与换行；代码格式由 Prettier（`.prettierrc.json`）决定。

## 目录

| 目录                                          | 内容                                                                                                         |
| --------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `bin/`                                        | CLI 入口 `math.ts`（`bun run math`）                                                                         |
| `src/math/`                                   | 数学服务：检索、库、形式化与检查                                                                             |
| `src/solver/`                                 | 求解运行、研究会话、协作、归档与最终验收                                                                     |
| `src/runtime/`                                | 与 Codex 等模型运行时的连接                                                                                  |
| `apps/web/`                                   | 可选的网页工作台（服务端与 `client/`），不得成为 CLI 的依赖                                                  |
| `docs/web/`                                   | 官网源码，`bun run build:site` 构建到 `out/site`                                                             |
| `tests/`                                      | vitest 单元与集成测试；`tests/fixtures/` 为逐字节比对的夹具                                                  |
| `scripts/`                                    | 构建、导入、部署与运维脚本                                                                                   |
| `scripts/e2e/`                                | 浏览器端到端测试及其共用模块                                                                                 |
| `scripts/mathematics/`、`scripts/math-tools/` | 数学库构建、回放与外部数学工具脚本                                                                           |
| `ops/systemd/`                                | 备份、监控与快照保留的 systemd 单元                                                                          |
| `resources/`                                  | Lean/Mathlib 固定配置、CLI harness 配置、库与题目支持材料                                                    |
| `skills/`                                     | Lead 使用的固定研究 Skill                                                                                    |
| `research/`                                   | 研究协议、决策记录与题目研究材料                                                                             |
| `examples/`                                   | 可复验的示例与基准适配                                                                                       |
| `docs/`                                       | 使用与设计文档；`docs/history/`、`docs/releases/`、`docs/execution/`、`docs/maintenance/` 为带日期的历史记录 |
| `reports/`                                    | 研究报告                                                                                                     |
| `third_party/`、`LICENSES/`                   | 第三方与本项目许可                                                                                           |

## 保持原样的内容

以下内容是证据或被逐字节比对，不做格式化、重命名或改写：

- 归档目录：`accepted/`、`submitted/`、`in-progress/`、`results/`、`theoremos-review/`。路径与公开归档链接一致。
- `tests/fixtures/`、`docs/assets/`。
- `examples/knowledge-reuse/` 的证据记录（不在格式化范围内）。
- 生成文件：`src/math/frozenLibrarySearchData.ts`（由 `scripts/generate-web-library-search.ts` 生成）、`apps/web/client/app.css`（字体声明由 `tests/webFonts.test.ts` 比对）。
- 历史文档里的路径与版本号代表当时状态，不随代码搬迁更新。
- 已有证明、研究笔记与运行记录作为历史证据保留。

`scripts/web-scenario.ts` 与 `scripts/web-ui-controls.ts` 只是转发到 `scripts/e2e/` 的兼容入口，供冻结的 `theoremos-review/web-main/reproduce.ts` 使用，不要删除。

## 常用命令

```bash
bun run check          # 格式检查 + 三套类型检查 + vitest，提交前运行
bun run format         # 按 Prettier 改写源码
bun run typecheck      # CLI 与运行时
bun run typecheck:web  # 网页工作台
bun run typecheck:site # 官网
bun run build          # CLI bundle
bun run build:web      # 工作台
bun run build:site     # 官网
bunx vitest run tests/<name>.test.ts  # 单个测试文件
```

格式化范围是 `src`、`apps`、`tests`、`scripts`、`docs/web` 下的脚本与样式，加上 `docs/*.css`、`bin/math.ts`、`vitest.config.ts`。CI（`.github/workflows/verify.yml`）会执行 `format:check`。

## 浏览器测试

浏览器测试在 `scripts/e2e/`，用 Playwright 驱动，大多在 `package.json` 里有对应的 `test:*` 脚本。一律从仓库根目录运行：

```bash
bun scripts/e2e/test-web-<name>.ts
```

新增浏览器测试放进 `scripts/e2e/`，复用 `web-scenario.ts`、`web-ui-controls.ts` 等共用模块，并在 `package.json` 里补一个 `test:*` 脚本。

## 资源再生成

- 工作台标题字体：`scripts/subset-workbench-heading.py`（需要 FontTools）从 `docs/assets/fonts/` 的 `NotoSerifSC-ui*.woff2` 截取空白工作台标题用到的字（“想证明什么？”“今天”），重新生成 `TheoremOSWorkbenchHeading.woff2`；改标题文字时同步修改脚本里的字表，`scripts/build-web.ts` 把它复制进构建产物，`apps/web/client/research-conversation.css` 引用它。目前没有测试覆盖这个字体，改完后用 `bun run build:web` 构建，在空白工作台页面上确认标题显示正常。
- 官网与工作台截图：`scripts/capture-*.{ts,mjs}`，用法见 [docs/website.md](docs/website.md)。
- 自动库宿主回放：`scripts/mathematics/autoLibraryHostReplay.ts`，见 [docs/LIBRARY-HOST-CONFIG.md](docs/LIBRARY-HOST-CONFIG.md)。

## 提交

- 做最小的必要改动；修改运行时边界时跑相关测试和 `bun run build`。
- 不提交凭据，不改全局 Codex 配置，不为验证本地改动调用真实模型。
- 维护工作不得直接干预具体题目的求解过程（指导投递、改证明或进度、替题目提交）；问题应通过调度、上下文、工具、检索等通用机制修复。
