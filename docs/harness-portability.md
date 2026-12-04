# Codex runtime

The CLI and workbench use Codex to run proofs, formalize statements, review evidence, explain proofs and plan library work. Set the Responses API provider and model in the Codex profile. The workbench creates a separate profile for each run and supplies the user's API key to the Codex process.

For CLI runs, use `--codex FILE` or `--harness-executable FILE` for a custom binary. Use `--harness-profile DIR` to pin an explicit profile. The existing executable and configuration fingerprints remain compatible with saved Codex runs.

A solo proof can use the standard Codex binary. A proof-writing team uses the project's Codex build to link native delegation to isolated proof worktrees, checked handoffs and the shared budget. The host freezes the problem and runs a separate Lean check before accepting a proof. See the [proof workflow](codex-skill-runtime.md).

Saved runs from retired executors remain readable. To continue one, run the harness revision that created it with its original configuration.
