# TheoremOS

English · [简体中文](README.zh-CN.md)

TheoremOS is a Lean 4 research workbench from [WestlakeNLP, Westlake University](https://westlakenlp.com/). Start with a mathematical statement, review its formalization, then let a single agent or a team work on the proof. Each run preserves the source, attempts and Lean diagnostics. The host checks the complete original goal before it records a proof as accepted.

[Open the workbench](https://app.theoremos.top/) · [Browse proof records](https://theoremos.top/en/archive.html) · [Documentation](docs/README.md) · [Contributing](CONTRIBUTING.md) · [Star on GitHub](https://github.com/HuggingMath/theorem-os)

<a id="overview-film"></a>

[![TheoremOS workbench with problem input and research settings](docs/assets/workbench-desktop-en.png)](https://app.theoremos.top/)

[Watch the one-minute demo](https://github.com/user-attachments/assets/57562769-aa15-474c-87ff-73265f097ec8) · [Self-host the workbench](docs/web-workbench.md) · [Request hosted access](https://github.com/HuggingMath/TheoremOS/issues/new?template=early-access.yml)

<a id="快速开始"></a>

## Quick start

Run a proof check on your own machine without a model key or Mathlib. The example needs Linux, Git, Bun (1.4.0 in CI), Node.js 22+, Python 3, util-linux, Bubblewrap with user namespaces enabled, and Elan. See the [setup and replay guide](examples/getting-started/README.en.md) for details.

```bash
git clone https://github.com/HuggingMath/theorem-os.git
cd theorem-os
bun install --frozen-lockfile
elan toolchain install leanprover/lean4:v4.36.0
bun run math doctor --lean-only

# Choose a new directory outside the checkout.
export THEOREMOS_REPLAY="$PWD/../theorem-os-runs/first-replay"
bun run math example replay --dir "$THEOREMOS_REPLAY"
bun run math inspect --run "$THEOREMOS_REPLAY/result.json"
```

Lean rejects the first candidate on `0 + n = n`. The second uses `Nat.zero_add` and passes both goals. A successful replay reports `evaluated_passed` and `official: false`; the candidates are supplied by the example (`modelInvoked: false`). To have a model write a proof, follow the [agent run instructions](examples/getting-started/README.en.md#run-with-a-model).

## Find your way around

| Task | Start here |
| --- | --- |
| Submit a problem, inspect diagnostics or resume a run | [CLI guide](docs/usage.md) · [Web workbench](docs/web-workbench.md) |
| Review a formal statement before proving it | [Formalization](docs/formalization.md) · [Statement fidelity](docs/formalization-fidelity.md) |
| Understand how the solver works | [Run lifecycle](src/solver/run.ts) · [Research team](src/solver/agentTeam.ts) · [Final acceptance](src/solver/evaluation.ts) |
| Change a research policy or run a benchmark | [M1–M5 interfaces](docs/solver-modules.md) · [Examples](examples/README.md) |
| Make and test a change | [Contributing](CONTRIBUTING.md) · [CI workflow](.github/workflows/verify.yml) |

<a id="verified-proof-highlights"></a>
<a id="lean-eval-and-public-records"></a>

## Proof records

| Collection | What was verified |
| --- | --- |
| [Lean-Eval](accepted/README.md) | Ten archived submissions have official passing responses. The index links each response and identifies the system that produced the proof. To check one yourself, [reproduce the Dimitrov proof](examples/dimitrov/README.md) without a model key. |
| [IMO 2026](examples/imo2026/RESULTS.md) | TheoremOS + GPT-5.6 passed local Lean checks on all 15 goals across six formalized problems. The report gives the proof sources and explains how time was counted. |
| [Public proof archive](https://theoremos.top/en/archive.html) | Browse the OpenAI Math trajectories and their local checks. The [in-repository evidence](results/openai-math/README.md) documents individual targets and their provenance. |

These are historical results on fixed statements. Local verification is distinct from an official hosted pass; a collection of successful runs does not measure the current solver's pass rate.

Project-authored code is licensed under [AGPL-3.0-only](LICENSE). See [NOTICE](NOTICE) for third-party software and problem sources, and [CITATION.cff](CITATION.cff) to cite the version used.
