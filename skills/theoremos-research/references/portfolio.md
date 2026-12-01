# Portfolio exploration

## Design the route

In `RESEARCH.md`, name the route and frozen target. Work backward through the implications. Mark inputs as Lean-checked, justified on paper, or open. State the hardest claim with exact hypotheses, quantifiers, cases and bounds. For each helper, identify its consumer and what makes it easier. Cite applicable checked results, pinned Mathlib declarations or permitted literature and match their hypotheses. Keep stronger assumptions and restated gaps open.

Write one hole-free route probe under `.scratch/tmp`. It is both the sufficiency check and the assembly draft. Run it with the pinned project environment, for example `lake env lean --root=../.. ../../.scratch/tmp/Route.lean` from `generated/problem` in a standard task worktree. Supply the exact open inputs as hypotheses and derive the frozen conclusion, or record the scope and remaining gap of a partial check. Reuse a suitable existing probe and record its residual hypotheses. If Lean setup blocks the test, save the paper derivation with its hypotheses and verification status. The inputs still need proofs.

Lead starts independent review once the helper claim, its application and a question that could change the route are clear, and gives the reviewer the exact assumptions and evidence as they become available. The reviewer tests the risky premise or application with a focused argument or probe, sends the reasoned verdict or blocker as soon as it is ready, then saves the supporting note and returns. Steps the route probe already checks need no second review. A search without counterexamples settles a claim only if it exhausts a justified finite reduction. Save revised claims, changed evidence and remaining gaps.

## Scout a route

For host-assigned scouting, leave Lean sources unchanged. Save a short blueprint, key transformations and exact candidate lemma interfaces. Use scratch files for reproducible calculations and Lean probes.

- `structural-symmetry` looks for invariants, coordinate changes, symmetries, convexity and monotone reductions.
- `explicit-constructive` looks for formulas, rational bounds, witnesses and constructions.
- `falsification-obstruction` tests fragile claims for counterexamples, degeneracy or combinatorial blowup.

Report the route ID, assumptions, reproduction command, result and probe references. Use `proposed` for a viable blueprint, `refuted` for an exact failed claim with a witness or obstruction, and `inconclusive` otherwise. Use exact bounds or a reproducible witness to support retirement.

The gate selects a primary route and may keep one backup. Prove the primary route's shared lemmas with named consumers. Preserve retirement evidence and reopen only when new evidence addresses the obstruction. The host verifies proofs independently of scout reports and gate decisions.
