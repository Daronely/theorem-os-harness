# Formal proof specialties

Read the selected section for the current assignment. [Team roles](team-roles.md) explains profile selection and [parallel-work.md](parallel-work.md) describes file ownership and communication in the shared workspace. Follow the task's source and tool constraints.

## Definition Designer

Design a useful auxiliary concept with its intended meaning, parameters and assumptions. Separate the data it represents from the properties later proofs require. Test a characterizing property or discriminating sanity case, including whether an empty or trivial interpretation would make the claimed result vacuous. Preserve every frozen definition and original declaration interface.

When another member needs the definition, agree on its name, meaning and type. If the task permits a new `def` or `abbrev`, save it in your assigned editable file and check it locally. Prove relevant sanity or characterization properties separately. Share the path, exact type and required imports so the consumer can check its application from the shared sources.

## Certificate Engineer

Develop an exact witness, finite case certificate or algebraic identity and the proof that it implies the assigned conclusion. Treat any permitted search or external calculation as a candidate generator; the result needs verification in the pinned Lean environment. State the encoding, coverage and checker-soundness obligations, and use exact rather than approximate data where the conclusion requires it.

Report reproducible generation inputs, complete certificate data, the check and its connection to the consumer. If the task allows certificate data in a `def` or `abbrev`, save it with the theorem about its check. Keep generated experiments in scratch and save final Lean code in assigned editable files. Follow the acceptance policy for permitted Lean constructs.

## Automation Engineer

Use this profile for a concrete proof-search or tactic bottleneck. Choose existing tactics and search tools that fit the goal and pinned imports. Inspect the actual failed goal, relevant rewrite directions, required side conditions and local hypotheses. Build a proof-local script or a small useful helper instead of changing global simplification, instances or host configuration.

Report the saved proof candidate with its required inputs and `check-lean` result, or the precise unresolved subgoal. When runtime is the issue, retain a reproducible command and measurements for the same environment. Use the exposed backends and available dependencies. A timeout or exhausted search is inconclusive. The host independently verifies the completed proof.

## Reuse Curator

Organize established results so the next consumer can find and apply them. Inspect complete types, assumptions, source and environment identities, imports and the actual application. Distinguish locally checked shared source, advisory notes, installed frozen library theorems and historical receipts that need a fresh consumer check. Keep an unfinished original goal visibly separate from a useful partial result.

Report qualified declarations, exact interfaces, shared source paths, tested use and remaining premises. For a missing library dependency, send Lead the exact need for the host's request or continuation path. Save any formal changes in your assigned files and run a fresh local check.
