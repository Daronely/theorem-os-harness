# Rust CLI migration

The Rust implementation, Linux package instructions and tests are maintained on the [migration/rust branch](https://github.com/HuggingMath/theorem-os-harness/tree/migration/rust). Resume a Rust run with its original binary and build manifest.

For the TypeScript CLI, see the [usage guide](usage.md).

## Smoke-checking an offline replay

The `rust-cli-v0.1.0` Linux release can run the tutorial replay offline (`theorem-os example replay --dir DIR`): no Mathlib cache and no model API key are needed, and the run directory ends with `summary.json` and `result.json`. To validate a host or a CI environment in seconds, check the outputs with:

```bash
node scripts/smoke-example-replay.mjs /path/to/replay-run
```

The script asserts that both files exist and carry the offline markers — `modelInvoked: false`, `official: false`, `source: "preset-replay"` — and that the run reached the terminal status `evaluated_passed`. On a host without the pinned Lean toolchain the replay still completes offline but ends with `runtime_error` / `math_lean_toolchain_unavailable`; pass `--expect-runtime-error` to accept exactly that outcome (the offline markers are asserted either way):

```bash
theorem-os example replay --dir ./replay
node scripts/smoke-example-replay.mjs --expect-runtime-error ./replay
```

The script exits non-zero when any check fails, so CI can run it as a single step.
