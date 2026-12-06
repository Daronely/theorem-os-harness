# Organize parallel research when it helps

Delegate only when delegation is exposed and permitted in this session. A useful independent assignment has a concrete question and an inspectable output, such as a source survey with hypothesis mapping, a counterexample search, an exact library declaration, or a locally checked helper. Account for coordination and duplicated work.

Give an investigator the original statement and enough definitions and environment context to understand the assigned question. For an independent review, avoid supplying the answer it is expected to endorse. Retain disagreements and check the supporting artifacts before deciding what to integrate.

## Persistent proof-writing team

Each run has its own isolated worktree. Lead and all Codex native team members share that workspace and save edits directly in their assigned files. Lead chooses the decomposition, route and assignments, with at most one writer per editable Lean file at a time. When work would overlap, use unique scratch probes, assign separate editable files where available, or hand the same file to another writer after the previous writer has finished. Assign a writer for shared `RESEARCH.md` too. Explicitly configured host limits apply to the team as a whole.

### Collaboration and math tools

Use the exposed native collaboration tools (`features.multi_agent_v2`) for proof work. Use `spawn_agent` and `followup_task` for assignments, `send_message` for findings and questions, and `list_agents`, `wait_agent` or `interrupt_agent` to coordinate turns. Use native agent paths such as `/root` for Lead and `/root/NAME` for peers, or native thread IDs where supported. Members can message peers. Lead dispatches and coordinates the flat team. A member's final answer reaches its parent and remains advisory.

The host exposes `theoremos_team` only when route approval is required. Lead calls its sole operation, `publish_plan`, with `goals: [{theoremName, objective}]` covering every original target and optional `investigations`. Return after publishing. The host starts a fresh proof thread with the approved route in the same run workspace.

If the host exposes the published mathematics library, search it and read exact declaration sources. Send Lead the declaration name, premises and intended application when installation is needed. Follow the generated tool help for a request so the host can prepare a frozen continuation.

Use `followup_task` for a new or revised assignment. Saved files are already in the shared workspace. Use `send_message` for a finding, blocker or route update so the recipient can act on it during the turn.

### Start and reassess

Use the [Lead charter](team-roles.md#lead--organize-and-connect-the-work) to identify complementary work from the statement and definitions. Scouting and review can start while the route and helper types are open. For formal helper proofs, follow the charter's route check and review. Give the exact type, name the consumer and the first usable output, and specify the work and files Lead retains.

When no useful assignment is ready, inspect the relevant definitions, run a focused probe or check a clear direct proof. Reconsider ownership when a finding, failed check, blocker or new gap creates a useful question. Lead chooses the route, timing and team size within host capacity.

While a member owns a gap, work on its consumer or a different gap. Request the first useful finding or use `wait_agent` if the next step needs that result. Different tactics for the same target still overlap. Explore a specific unresolved route question and report the smallest finding that can distinguish the routes. When one member owns the original target in full, Lead handles integration and targeted support or review.

### Identity and assignments

The durable responsibilities are Lead and mathematical researchers who can write Lean. Lead may research and prove as well as coordinate. Match [domain knowledge](domain-experts.md) to the missing concept, hypothesis or mathematical tool, and [work responsibility](team-roles.md) to the result needed. A Lean interface failure may need a Library Scout or Debugger rather than more domain reading. Read the selected section and relevant linked passages. The expert chooses the reasoning and proof approach.

Make `spawn_agent` and `followup_task` messages self-contained. Give the concrete gap or proposed declaration, relevant definitions, known inputs, intended consumer and first usable result. Name the editable paths assigned to the member and a unique scratch path when needed. If only one editable proof file is available, assign one writer and give other members research, review or scratch work. Distinguish checked inputs from conjectures.

An optional `Profiles:` line can list catalogue IDs or slugs, such as `Profiles: prover, D006`. Include the relevant Skill reference paths and any specific guidance the member needs in the assignment. Put custom expertise in the body. When a passage informs a finding, name its anchor and application in the message or `RESEARCH.md`.

Use `fork_turns: "none"` with a self-contained question when prior conversation is unnecessary, especially for independent reconstruction or review. Use `"all"` when continuing work that needs inherited conversation, which may contain tentative answers or obsolete results. Either way, the source files are in the shared workspace. For a review, select a member who did not produce the work, identify fixed evidence and record prior exposure.

When an assignment changes, read the new instructions, current saved files and relevant messages before proceeding. Retain earlier findings with their original assumptions and evidence. Lead may interrupt obsolete work and transfer its file ownership once the previous writer has stopped.

### Keep findings moving

Report the first usable finding, local probe result or blocker when it can affect a peer's work. Send the exact claim, assumptions, argument or diagnostic, file path and remaining uncertainty. If Lean reports an infrastructure fault, include the failing command and actual diagnostic. Distinguish that from a mathematical or type error.

Save the useful source in your assigned file and run the generated `check-lean` command. A helper that can be checked without an unfinished target is useful on its own. Share its exact fully qualified name, type, dependencies and the result of the check. For a peer application, save a focused probe under a unique scratch path and report the command, result and any remaining hypotheses. Preserve attribution in the notes.

For a computational finding, record the assumptions, domain, command, inputs and decisive output (such as a witness or failed constraint). A plotted pattern is a conjecture until checked. Give the next user the path to the reproducible work.

### Handoff and limits

When a dependency or Lead decision blocks the task, save your assigned files and send the earliest unresolved step, its dependencies and the next useful check. Coordinate any `RESEARCH.md` updates with its writer, then return. Lead can use `followup_task` when the dependency is ready. For a file handoff, wait until the previous writer has stopped before reassigning the file.

When the host reports a finite allowance or hard turn deadline, save useful partial work at natural milestones and return before cutoff. A configured hard native-turn limit can interrupt an unfinished request. Respect actual run limits and report observed usage.

### Shared research and saved findings

Share route updates through `send_message` and keep reproducible findings in the worktree-root `RESEARCH.md`. Lead assigns one writer for that file or gathers member messages and records them. Save the exact claim, scope, source or probe path, evidence and first open step. Include the producer when using a peer finding. Historical artifacts retain the meaning of the workflow that produced them. Check such evidence against the current source and hypotheses before reuse.

<a name="source-checking-and-adoption"></a>

### Source checking and integration

Use a peer's saved source directly in the shared workspace after confirming the relevant files and signature. Check the exact application locally and tell Lead if any requirement differs from the expected interface. Lead coordinates integration in the assigned Lean files. Follow frozen source constraints, add helpers only where allowed and keep scratch probes separate from final sources.

Lead collects the results, resolves overlapping ownership, runs `check-lean` on all editable Lean files, and returns after members finish or are stopped. The host stops all writers, freezes the shared sources and independently checks every original target before accepting the whole problem. Member messages and local checks are advisory.

Without a team in the current session, continue in the run workspace and follow its generated tool help.
