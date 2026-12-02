# Check your first proof

English · [简体中文](README.md)

This tutorial proves two statements about natural numbers: `n + 0 = n` and `0 + n = n`. Start with the preset replay to see Lean reject one proof and accept its repair. It uses only the Lean standard library; you do not need Mathlib, FUSE, a model account or an API key.

## Set up

From the root of the checkout on Linux, you need Git, Bun 1.4.0, Node.js 22 or later, Python 3, util-linux, and Bubblewrap with user namespaces enabled. You also need Elan on your PATH. If you do not have Elan, the repository provides an [installer](../../scripts/install-elan.sh); after installing it, add `$HOME/.elan/bin` to your PATH.

```bash
bun install --frozen-lockfile
elan toolchain install leanprover/lean4:v4.36.0
bun run math doctor --lean-only
```

At this point `No project selected` is expected: the tutorial project does not exist yet. Resolve any failed checks before continuing.

## Replay and inspect

Choose a **new directory outside the checkout**. The replay creates the project there and saves both attempts; it will not overwrite a previous run.

```bash
export THEOREMOS_REPLAY="$PWD/../theorem-os-runs/first-replay"
bun run math example replay --dir "$THEOREMOS_REPLAY"
bun run math inspect --run "$THEOREMOS_REPLAY/result.json"
```

The first candidate tries `rfl` on both goals. Lean rejects it on `0 + n = n`. The second candidate uses `Nat.zero_add`; the host then checks both original goals. Look for `evaluated_passed` at the end of the replay. The first rejection is part of the example.

| File in the replay directory | What to look for |
| --- | --- |
| `summary.json` | `source: "preset-replay"`, `modelInvoked: false` and `official: false`. The model name in the inspection report is configuration; the replay supplied both candidates. |
| `result.json` | The overall `status` is `evaluated_passed`. Under `evaluator.verification.verification.results`, each original goal has a `kernel_verified` receipt. |
| `workspace/generated/addition/Submission.lean` | The two theorem statements and their accepted proofs. |

`inspect` reads the saved report. To run Lean again, use another new replay directory. To independently check a published proof, see the [Dimitrov verification guide](../dimitrov/README.md).

## Run with a model

Use a separate case for a model run. Install the Codex CLI, replace both placeholders below with an authenticated profile directory and a model your provider supports, and run the preflight. If `codex` is outside your PATH, set `DEEPSCIENTIST_MATH_CODEX_EXECUTABLE` to its absolute path.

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

`prepare` and `check` do not call a model. A `prepared` result means the case is ready; no proof has been accepted yet. The following command starts model work and may incur provider charges:

```bash
bun run math example resume --dir "$THEOREMOS_CASE"
```

This case allows up to three turns. Once reported usage reaches 12,000 tokens, the solver starts no further turns; an in-flight turn can exceed that threshold. There is no time limit. The example disables the optional explanation after acceptance because it would use a separate model budget. After an interruption, use the same directory and `resume` to keep the saved limits and cumulative usage.
