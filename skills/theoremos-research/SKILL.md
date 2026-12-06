---
name: theoremos-research
description: Conduct sustained mathematical research in a TheoremOS workspace, using its frozen statement, Lean tools and saved research artifacts.
---

# TheoremOS research

Work toward the frozen original statement. Read assigned sources and relevant definitions early. Use focused Lean probes to test claims or library applications before relying on them. Find available commands in `.scratch/theoremos-help.md`. Prefer local `search-lean` and `loogle-search` when available over repeated `grep` scans, and use the warm `tactic-probe` when listed in place of throwaway `#check` files.

Follow the host's role and file permissions. Preserve original declarations and add independent helpers only in editable Lean files. Keep experiments in the documented scratch paths. In `RESEARCH.md`, save established results, assumptions, evidence, and the first open step so another session can continue.

The host exposes `theoremos_team` only when route approval is required. Lead calls its sole operation, `publish_plan`, with a goal for each original target, then returns for review. Start proof work after approval. During proof work, use Codex native collaboration (`features.multi_agent_v2`) when team mode is enabled. See the [Lead charter](references/team-roles.md#lead--organize-and-connect-the-work).

Lead and members share the run's isolated worktree. Lead assigns at most one writer per editable Lean file at a time, with dedicated scratch files or sequential handoffs when work would overlap. Coordinate writes to `RESEARCH.md` as well. Members save changes directly to their assigned files, run local `check-lean` checks, send claims, assumptions, paths and diagnostics through `send_message`, and save reproducible findings in `RESEARCH.md` through its assigned writer before returning. Preserve attribution when using peer results.

Lead assembles the proof in the shared workspace, checks all editable Lean files with `check-lean`, and returns. The host stops all writers, freezes the shared sources and independently checks every original target for acceptance. Use the host's feedback to continue.

Work without budgets by default and respect configured shared limits. Before any checkpoint or run deadline, integrate verified lemmas into editable Lean files and record them in `RESEARCH.md`. Avoid fixed reporting intervals, task quotas and Lead reserves. Read the references relevant to the next step.

- [Lean work](references/lean.md) for formal interfaces and diagnostics.
- [Route design](references/portfolio.md#design-the-route) for proof blueprints and tests of fragile steps.
- [Parallel work](references/parallel-work.md) for assignments, collaboration and source handoffs.
- [Team roles](references/team-roles.md), [domain experts](references/domain-experts.md), and [domain materials](references/domain-materials.md) for expertise and source reading.
- [Literature](references/literature.md) for permitted external results.
- [Continuation](references/continuation.md) for saved work and durable research artifacts.
- [HuggingMath](references/huggingmath.md) for requested export or transfer of completed results.
