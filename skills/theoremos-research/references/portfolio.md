# Portfolio exploration

## Design the route

In `RESEARCH.md`, name the route and frozen target. Work backward through the implications. Mark inputs as Lean-checked, justified on paper, or open. State the hardest claim with exact hypotheses, quantifiers, cases and bounds. For each helper, identify its consumer and what makes it easier. Cite applicable checked results, pinned Mathlib declarations or permitted literature and match their hypotheses. Keep stronger assumptions and restated gaps open.

Write one hole-free route probe at a unique path under the Lean project's `.scratch/tmp/`. It serves as the sufficiency check and assembly draft. Run the generated `check-lean` command with the probe's project-relative `--file` path. Supply the exact open inputs as hypotheses and derive the frozen conclusion, or record the scope and remaining gap of a partial check. Reuse a suitable existing probe and record its residual hypotheses. If Lean setup blocks the test, save the paper derivation with its hypotheses and verification status. The inputs still need proofs.

Lead starts independent review once the helper claim, its application and a question that could change the route are clear, and gives the reviewer the exact assumptions and evidence as they become available. The reviewer tests the risky premise or application with a focused argument or probe, sends the reasoned verdict or blocker as soon as it is ready, then saves the supporting note and returns. Steps the route probe already checks need no second review. A search without counterexamples settles a claim only if it exhausts a justified finite reduction. Save revised claims, changed evidence and remaining gaps.

## Scout a route

For a scouting assignment, save a short blueprint, key transformations and exact candidate lemma interfaces. Use unique scratch files for reproducible calculations and Lean probes and leave the proof files to their assigned writers.

- `structural-symmetry` looks for invariants, coordinate changes, symmetries, convexity and monotone reductions.
- `explicit-constructive` looks for formulas, rational bounds, witnesses and constructions.
- `falsification-obstruction` tests fragile claims for counterexamples, degeneracy or combinatorial blowup.

Report the route ID, assumptions, reproduction command, result and probe references. Use `proposed` for a viable blueprint, `refuted` for an exact failed claim with a witness or obstruction, and `inconclusive` otherwise. Use exact bounds or a reproducible witness to support retirement.

Lead selects the route and assigns shared lemmas with named consumers. Preserve evidence for discarded routes and revisit them when new evidence addresses the obstruction. The host verifies proofs independently of scout reports and Lead's route decisions.
