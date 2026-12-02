# Recheck the archived Dimitrov proof

Verify [the submitted proof](../../accepted/dimitrov/Submission.lean) of a lower bound for the house of an algebraic integer against [the frozen Lean-Eval statement](https://github.com/leanprover/lean-eval/blob/38361be884302c7edce1908c4aef8296eb2cb27e/generated/dimitrov/Challenge.lean). This uses the released proof kit, Lean and Mathlib; it needs no model, account, API key or TheoremOS installation.

## Stage the public files

From the root of this checkout, choose a new directory on a volume with room for Mathlib. Our Lean-only run used about 7.4 GiB in the kit directory, excluding the Lean toolchain. On Linux, the preparation script needs Bash, curl, unzip, sha256sum, cmp, Python 3 and network access.

```bash
run_dir="$PWD/../dimitrov-recheck"
bash examples/dimitrov/prepare.sh "$run_dir"
cd "$run_dir/theoremos-dimitrov-proof-kit"
```

The script checks the ZIP against its pinned SHA-256, compares the statement with the upstream Git revision, compares the proof and environment files with this checkout, and checks the kit's file hashes. This step has not run Lean.

## Run Lean

With Git and [Elan](https://lean-lang.org/install/) on PATH, run:

```bash
python3 verify.py --prepare --lean-only
```

The first run fetches the pinned Lean 4.35.0-rc3 toolchain and Mathlib dependencies. The verifier builds the submitted proof, checks that it inhabits the stated type, and rejects dependencies on `sorryAx` or other axioms outside `propext`, `Quot.sound` and `Classical.choice`. A successful run prints `PASS: lean-only`. Read `verification-output/report.json` for the tool versions, axiom list and check results. If cache extraction reports `No file descriptors available`, raise the shell's soft limit (for example, `ulimit -Sn 65536` if the hard limit permits) and rerun the same command.

To run the original comparator and independent Nanoda kernel too, follow the [kit's full verification instructions](https://github.com/HuggingMath/TheoremOS/blob/0ab67da3d0f9262a46d6501d661d37a81d4257c0/proof-kits/dimitrov/README.md#step-3-build-external-comparator-tools-and-run-full-verification). These additionally require Go, Cargo/Rust and a C compiler. The resulting report has scope `lean-and-original-comparator`.

Both commands verify existing proof bytes on your machine. The [historical official result](https://github.com/leanprover/lean-eval-submissions/issues/2143#issuecomment-6215093969) comes from Lean-Eval. The [archive](../../accepted/README.md) describes the continued run that produced this proof; replaying its verification does not measure present-day autonomous solving performance.
