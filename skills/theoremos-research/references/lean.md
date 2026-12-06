# Work with exact declarations

Inspect the actual Lean type and surrounding namespace, variables, instances and imports before applying a similarly named lemma. Use native shell tools such as `rg` to search source text or the host-prepared declaration index, then read the matching source. The local tool help gives the index location. Use the run's library tools when you need frozen dependency metadata or an archived declaration. A name match alone is insufficient.

When elaboration fails, isolate the failing expression in a small probe using the same environment. Check implicit arguments, coercions, notation, universe levels and instance requirements as indicated by the real diagnostic. Recompile after a meaningful change; retain the exact error rather than replacing it with a broad claim that the mathematics is impossible.

When `.scratch/theoremos-help.md` lists `tactic-probe`, use it to try several candidate tactics or `--suggest` from one warm Lean goal before editing a larger proof. Results are advisory. Save the tactics you use in an editable Lean file and run `check-lean` on the saved proof. Final acceptance requires independent host verification.

Use the generated `check-lean` command directly and inspect its JSON `classification`, `firstBlocking` and `diagnosticArtifacts`. Its exit status is part of the result. A shell pipeline ending in `head`, or a later successful `cat`/`echo`, can hide the compiler's failure. For a manual shell check, redirect output to a file, save the compiler status immediately, then preview the file and return the saved status.

Use the prepared environment and its health result for the first focused check. An unfamiliar dependency layout, a symlink's small apparent size or a missing global tool path does not establish an environment failure. Investigate dependencies when the actual check or health result reports a fault, preserving that diagnostic.

An `infrastructure-error` identifies an environment fault. `leanStarted: false` confirms compilation did not start. Report its error code, fingerprint and recovery to Lead or the host, preserve source work, and retry after a repair or changed health result. Use `check-lean --health` with the run workspace to check the actual namespace's sealed mount, lease and pinned compiler. An invisible mount or host PID inside sandbox `/proc` does not establish that the host helper died. Avoid repeated compilation or assembly attempts against the same failed environment.

Computational examples can refute a proposed intermediate claim or guide a conjecture. A successful finite search or numerical experiment does not prove an unrestricted statement. Keep executable experiment code, parameters and output if it informs a route decision.

A reusable helper needs its full type, explicit assumptions and required source context. Prefer a declaration that can be checked independently of the still-open original target. Keep any unresolved hypothesis explicit. In team mode, save the helper to its assigned file and send Lead the path, signature, assumptions and check result. In solo mode, follow the generated tool help for any available standalone declaration check.

Before returning a complete proof, run `check-lean` on all editable Lean files and address its errors. The host stops writers before freezing the shared sources and verifies all original targets and trusted source constraints independently. Preserve the frozen problem and environment.
