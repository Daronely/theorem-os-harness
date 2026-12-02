# Examples

## Start here

[Replay a first proof](getting-started/README.en.md) to see Lean reject a candidate, check a repair and verify both original goals. The replay needs Linux, the pinned Lean toolchain and Bubblewrap. It uses the standard library and preset candidates, so it needs neither Mathlib nor a model key. The same guide covers starting from unfinished proofs with a configured model.

## Benchmarks

| Example | What you can do |
| --- | --- |
| [IMO 2026](imo2026/README.md) | Run the solver on the public Q1 formalization with a configured Codex profile, pinned Mathlib and FUSE. To inspect earlier runs without a model, open the [archived proofs and verification receipts](imo2026/results/20261024/README.md). These are local Lean checks. |
| [PutnamBench](putnambench/README.md) | Inspect a seeded sample and request-budget calibration. Reproducing the experiment requires its historical scheduler and matching Lean/Mathlib versions. The sample covers only statements the adapter could import. |
| [First Proof Batch 3](first-proof/README.md) | Inspect the fixed problem texts and check which Lean translations are ready for review, without calling a model. A solving run requires an approved translation; passing its Lean check does not award an official First Proof result. |

## Research and reproduction

| Material | What to inspect or reproduce |
| --- | --- |
| [Dimitrov's lower bound](dimitrov/README.md) | Match a published proof kit against the upstream statement and this repository's archived submission, then check it locally with Lean. No solver or API key is needed. |
| [Research components](components/README.md) | Generate and check a task-ordering component locally without Lean or a model. The [component experiments](components/EXPERIMENTS.md) use a historical scheduler; the local check tests ordering constraints, not whether a strategy solves more problems. |
| [Reusing a reciprocal inequality](knowledge-reuse/reciprocal/README.md) | View recorded Lean checks for a successful application, a missing assumption and a counterexample. Rechecking needs Docker and the pinned local worker image. The browser replays the records; this example does not run whole-problem acceptance. |
| [Finite Boolean constraints](finite/old-b1-nine-constraints.json) | Use the CLI's [finite checker](../docs/solver-modules.md) to enumerate assignments for this exact input. Its count applies only to the encoded constraints, not the original geometry problem. |
