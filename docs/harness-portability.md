# Codex runtime

The CLI and workbench use Codex to run proofs, formalize statements, review evidence, explain proofs and plan library work. Set the Responses API provider and model in the Codex profile. The workbench creates a separate profile for each run and supplies the user's API key to the Codex process.

For CLI runs, use `--codex FILE` or `--harness-executable FILE` for a custom binary. Use `--harness-profile DIR` to pin an explicit profile. The existing executable and configuration fingerprints remain compatible with saved Codex runs.

New solo and team runs use standard Codex. A team shares one proof checkout, and the host independently checks all original targets after the team stops. Use a Responses profile for team runs. The default Sub2API profile and the Web Responses relay support a shared token limit. Other direct Responses profiles have no team-wide token accounting. See the [proof workflow](codex-skill-runtime.md).

Saved runs from retired executors remain readable. To continue one, run the harness revision that created it with its original configuration.
