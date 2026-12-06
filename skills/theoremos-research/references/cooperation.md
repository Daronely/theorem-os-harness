# Cooperative delivery

Use this reference for an assignment in the shared native team. Read the [shared rules](#shared-rules) and the section for [Lead](#lead-plan), [proof work](#proof-delivery), [research](#research-delivery) or [independent review](#independent-review). For incomplete work, see [gap and check reports](#gaps-blockers-and-checks), [Lead decisions](#required-lead-decisions) and [feedback](#feedback-and-corrections). Historical runs that used host scheduling retain their own pinned Skill and runtime.

## Shared rules

Lead and members work in one shared run workspace. Give each editable Lean file and `RESEARCH.md` one writer at a time. Use distinct scratch probe paths. For a sequential handoff, confirm the previous writer has stopped before assigning the file again.

Preserve frozen original declarations, existing imports and source constraints. Follow the current task and `.scratch/theoremos-help.md` for exact paths and tools. Save edits directly to assigned files and use local `check-lean` for diagnostics.

## Lead plan

Read the frozen targets and design the route. If the host requires route approval, call the sole `theoremos_team` operation, `publish_plan`, with one objective for each original theorem, then return for review. Start proof work and dispatch after approval.

### Task interfaces

During proof work, give assignments through native Codex collaboration. Name the original target or helper, its exact type, assumptions, consumer and file ownership. Include enough frozen problem and environment context to make the assignment self-contained. See [optional task forms](#optional-task-forms) for exploratory work.

### Revisions

Tell affected members when a hypothesis, file assignment or route changes. Record the decisive evidence in `RESEARCH.md`, retain prior findings in their original scope, and use native followup or interruption to update the work.

### Optional task forms

A route probe can take proposed helper statements as explicit hypotheses and test whether they suffice for the original target. To scout an uncertain step, request a specific counterexample, library application or feasibility check. State what result would change the route.

## Proof delivery

Save the declaration in its assigned editable Lean file. Run a local check and send Lead the path, exact signature, assumptions and diagnostics. Record reproducible details in `RESEARCH.md` in coordination with its writer, then return. When the proof is incomplete, report an intermediate [research finding](#research-delivery) that can help a consumer.

Lead coordinates assembly and checks all editable Lean files. The host stops all writers, freezes the shared sources and independently checks the whole problem after Lead returns.

## Research delivery

Send the exact claim, argument or decisive evidence, assumptions and remaining gap with `send_message`. Save reproducible inputs, code and diagnostics in assigned notes or scratch files and give the `RESEARCH.md` writer the relevant paths. State which peer or original goal could use the result.

## Independent review

Review a fixed claim and source version. Report decisive evidence and relevant prior exposure to Lead. Test concrete uncertainties with a unique scratch probe and leave the reviewed files intact. A review is advisory to Lead and the host.

## Gaps, blockers and checks

Name the current consumer, the conditions already established and the next missing inference. Keep a scoped negative result tied to the exact claim tested.

### Mathematical gap

Give the current reduction, the remaining assertion and its exact assumptions. Identify evidence that would resolve the gap or change the route.

### Blocker

Identify the first blocked inference or dependency. For a tool failure, include the command, diagnostic and affected path. If the next step depends on someone else's result, save the draft, message Lead and return.

### Assigned check outcome

Report the scope and outcome of the check, the commands or argument that support it, and any remaining conditions. An incomplete search supplies an inconclusive result.

## Required Lead decisions

Resolve the choice that affects the next work. Revise an interface, change routes, adjust ownership or continue with the current route based on the evidence. Tell affected members and retain the reason in `RESEARCH.md`.

## Feedback and corrections

Read the current source, host feedback and relevant native messages before continuing. If an earlier finding was mistaken, send the corrected conclusion and supporting evidence to the consumers and update the shared notes with its provenance.

### Delivered guidance

Read guidance available in the current assignment. Ask Lead about implications that change the proof route, file ownership or task scope and record the resulting decision when it affects future work.
