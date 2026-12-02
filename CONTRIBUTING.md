# Contributing to TheoremOS

English · [简体中文](CONTRIBUTING.zh-CN.md)

For a first run, start with the [README](README.md). To change the project, find the relevant code below and run the checks for that part. The [documentation index](docs/README.md) links to subsystem guides; [AGENTS.md](AGENTS.md) describes the runtime boundaries.

## Set up a checkout

Run commands from the repository root. The project pins Bun 1.4.0; CI also uses Node.js 22.

```bash
bun install --frozen-lockfile
```

Native proof checks need Lean. On Linux x86_64 or aarch64, [install-elan.sh](scripts/install-elan.sh) installs the pinned elan manager without selecting a toolchain. Use the Lean release pinned by the project or fixture you are checking. Local development checks do not need model credentials; do not call a live model or change global Codex configuration to validate a change.

## Find the code

| Area | Start here |
| --- | --- |
| CLI and proof runs | [CLI entry](bin/math.ts), [solver](src/solver/). Start with [run.ts](src/solver/run.ts) for the run lifecycle and [evaluation.ts](src/solver/evaluation.ts) for final acceptance. |
| Mathematics and model sessions | [Mathematics services](src/math/) own formalization, retrieval and verification; [runtime](src/runtime/) owns model connections. |
| Web workbench | [apps/web/](apps/web/) contains the optional service and its client. The CLI and mathematics services must work without it. |
| Public website | [docs/web/](docs/web/) contains the site source; the build writes to `out/site/`. Screenshot tools live in [scripts/capture/](scripts/capture/). |
| Tests | [tests/](tests/) contains Vitest suites; [scripts/e2e/](scripts/e2e/) contains browser scenarios and shared helpers. |
| Research and proof tools | [skills/](skills/) contains pinned research instructions, [resources/](resources/) contains proof environments and library inputs, and [research/](research/) holds protocols and decisions. See [examples/](examples/) for worked runs and adapters. |

## Check a change

Pull requests to `main` must pass three GitHub Actions checks: `verify` (including type checks and the CLI build), `verify-solver (4.34.1)` and `verify-solver (4.36.0)` (native Lean tests). If you rename a required job or change the Lean matrix, update the [main branch rules](https://github.com/HuggingMath/theorem-os/rules?ref=refs%2Fheads%2Fmain) as part of the change.

During development, run the closest test file, for example `bunx vitest run tests/webFonts.test.ts`. Before submitting code, run:

```bash
bun run check
```

This checks local Markdown file links in the main guides, checks formatting, type-checks the CLI, workbench and website, then runs Vitest. For a documentation edit, run `bun run check:docs`; append a Markdown path to check just that page. This does not check external sites or section anchors. Use `bun run format` to apply [Prettier](.prettierrc.json) to the source paths listed in [package.json](package.json). Builds, native solver checks and browser scenarios have separate commands:

| When the change affects… | Additional check |
| --- | --- |
| CLI or solver runtime boundaries | Run the affected tests and `bun run build` (headless CLI bundle). |
| Solver reliability with native Lean | `bun run test:solver-reliability`. See the **verify-solver** job in [CI](.github/workflows/verify.yml) for the Lean versions and Linux sandbox prerequisites. |
| Workbench behavior | `bun run build:web`, then the relevant Playwright scenario, for example `bun run test:web-login`. Install the test browser with `bunx playwright install chromium` if needed. |
| Public website | `bun run build:site`. See the [website guide](docs/website.md) for previews and screenshot capture. |

CI runs selected Vitest suites, builds, native checks and browser scenarios. Extended browser suites run on manual dispatch or when a calling workflow requests the full set. When adding a browser scenario, put it in [scripts/e2e/](scripts/e2e/), reuse the scenario helpers and add a corresponding test script to [package.json](package.json).

## Preserve evidence and generated assets

- Keep published archive paths and bytes stable: `accepted/`, `submitted/`, `in-progress/`, `results/` and `theoremos-review/`. Keep existing proofs, notes, run records, and the paths and versions quoted in historical documents intact.
- Keep `tests/fixtures/`, `docs/assets/` and the evidence in `examples/knowledge-reuse/` out of formatting passes. The [format exclusions](.prettierignore) also protect generated sources and byte-compared CSS.
- Regenerate the frozen library search data with [generate-web-library-search.ts](scripts/generate-web-library-search.ts). Preserve the font declarations in [app.css](apps/web/client/app.css); [webFonts.test.ts](tests/webFonts.test.ts) compares them. For a change to the empty workbench heading, update the character set in [subset-workbench-heading.py](scripts/subset-workbench-heading.py), run it with FontTools and Brotli installed, rebuild the workbench and check the rendered heading. The [library host guide](docs/LIBRARY-HOST-CONFIG.md) covers automated replay.
- Keep the wrappers [web-scenario.ts](scripts/web-scenario.ts) and [web-ui-controls.ts](scripts/web-ui-controls.ts): the archived [reproduction script](theoremos-review/web-main/reproduce.ts) imports those paths.

For maintenance, reproduce issues in isolation and fix the shared mechanism. Leave active proofs, researcher assignments, run progress and submissions to the solver unless explicitly authorized. Keep credentials out of commits.

## Security reports and upgrades

Use the [private reporting instructions](SECURITY.md) for suspected vulnerabilities.

Before upgrading, check [GitHub Releases](https://github.com/HuggingMath/theorem-os/releases) for tagged versions. The [v0.1.0 notes](docs/releases/v0.1.0.md) describe the research preview and the CLI names retained after the project was renamed. For a workbench deployment, consult the [dated release records](docs/releases/) for the relevant build.
