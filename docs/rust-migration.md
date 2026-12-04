# Running the Rust migration branch

The first Rust release targets the Linux CLI. It covers single-agent proof runs, live Codex teams, Lean statement checks and independent proof acceptance, run recovery, and user-selected Lean library packs.

The browser workbench is outside this release. Automatic proof explanations, automatic library generation and benchmark reporting are optional workflows and do not gate the CLI release. The existing tools and historical archives remain available for compatibility.

The Rust-only runtime uses Lean, Git, Bubblewrap and Codex as external executables. It runs without Bun or Node.js. Teams use the [TheoremOS Codex backend](../scripts/codex-backend/README.md) with AgentControl enabled.

From the checkout, with Cargo and Rust 1.95 or later:

```sh
cargo build --locked --release -p theorem-os --bin theorem-os --bin theorem-os-agent
./bin/theorem-os --help
./bin/theorem-os check-finite --input examples/finite/old-b1-nine-constraints.json
```

Download the Linux x86-64 archive from the successful Rust Linux CLI GitHub
Actions run or [build the same archive locally](linux-cli.md). To install only
the CLI from a local build, copy `target/release/theorem-os` to an installation
directory. The installed binary can run `example replay` and
`build --native-only` without the checkout or a JavaScript runtime. For an
installed binary, build manifests default to
`${XDG_STATE_HOME:-$HOME/.local/state}/theorem-os`. Set `--state-root` to save
them elsewhere. Keep the same installation directory and executable when
resuming a run.

To run your own standard Lean task, prepare a new workspace and a Rust-only
manifest. Pass the `buildManifestRef` printed by `build` to the run. Keep the
run output outside the proof workspace. Use the same arguments and add
`--resume` to continue a saved run.

```sh
./target/release/theorem-os bootstrap-lean-task --environment standard \
  --source Challenge.lean --task-file task.md --workspace work
./target/release/theorem-os build --native-only
./target/release/theorem-os run --workers 1 --workspace work --task-file task.md \
  --output result.json --build-manifest /absolute/path/to/manifest.json
```

Supply `--library-pack PACK.json` at preparation to pin a local library pack
into the starting commit. The solver and independent verifier both check the
frozen modules.
Use `--definition-targets Name,Namespace.Other` at preparation for definitions
whose bodies are part of the task. Lean checks those implementations and any
theorems that depend on them. Existing definitions outside the target list stay
frozen.

For a live team, replace `--workers 1` with `--agent-team 2` and select the
patched backend with `--codex /absolute/path/to/codex`. The CLI defaults to
`out/codex-backend/codex` in the checkout. For an installed CLI, pass
`--codex` or set `THEOREMOS_CODEX_BACKEND_EXECUTABLE` to the installed backend.
The team size includes the Lead.
Use `--startup-only` to preflight the team without a model turn. Replace it
with `--resume` to start the saved run. For the addition tutorial, use
`example prepare --agent-team 2 --codex /absolute/path/to/codex --dir DIR`
and then `example check --dir DIR` and `example resume --dir DIR`.
Use the Sub2API profile or a Responses profile whose model supports Codex
multi-agent v2.
To verify a live provider and the patched backend on a new disposable task, run
`bun scripts/test-native-live-team.ts /absolute/path/to/codex /path/to/new-output`.
It uses the configured provider within a turn and token limit, interrupts after
a member turn is acknowledged, and records the resumed team and independent Lean
checks in `evidence.json`.

For Mathlib 4.36.0, prepare with `--environment mathlib` and use a manifest
from `build --native-only`. Install the built packages at the revisions in the
generated `lake-manifest.json` under the Lean project's `.lake/packages`, or
point `DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS` to the installed package root.
Keep the package checkouts at their locked commits and keep generated files in
`.lake`. For example, a ProofWidgets checkout used for a JavaScript build can
have a generated `widget/package-lock.json.hash`. Use a clean copy of that
checkout for Rust proof runs.
Use explicit imports whose dependencies can be rebuilt offline from Lean
source. During a proof run, the candidate can add explicit `Mathlib.…` imports
from the same locked packages. The verifier rebuilds their dependencies and
includes the source digest in checkpoint and final acceptance. The team test
adds `Mathlib.Tactic.Lift` to a task that starts with
`Mathlib.Tactic.Linter.DirectoryDependency`.

For `import Mathlib`, set `DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS` explicitly
to a complete compiled package tree from a trusted build of the exact revisions
in the task's lockfile. Rust verifies the Git source and seals the installed
compiler artifacts in a read-only image. The run and its Lean receipts bind
that image. Separate sandboxes elaborate the statement and candidate, then the
kernel replays the candidate declarations against the sealed Mathlib base.
Keep the package tree and saved image available when resuming. The first run
creates the image in the run directory. You can reuse it across runs with
`--proof-environment-cache-dir /absolute/path/to/private/cache`.
The Rust verifier also stages the package files and temporary image on that
cache's disk. Choose a cache on a larger volume if the system disk is short on
space. For standalone statement checks, the disposable cache follows `TMPDIR`.
For a task with explicit imports that depend on Lake build artifacts, pass
`--compiled-mathlib` at run time and again on resume. It uses the same trusted
compiled image. For example, a candidate can add `Mathlib.Data.Nat.Init` even
though its full dependency tree cannot be rebuilt by the source-only path.

| Native entry                                                                         | Contract retained                                                                                                        |
| ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------ |
| `build`                                                                              | Invoke esbuild, hash the sources and bundles, and durably publish the solver build manifest                              |
| `batch`                                                                              | Run prepared jobs with bounded concurrency, isolated logs, checkpoint-friendly cancellation and persisted outcomes       |
| `doctor`                                                                             | Check tools, credentials and connectivity, prepare a dependency image and verify its read-only mount                     |
| `edit`                                                                               | Queue approval for an exact saved plan version after validating the run and locking its journal                          |
| `inspect`                                                                            | Export the archived plan or inspect independent, cooperative and agent-team records as JSON or Markdown                  |
| `bootstrap-lean-task`                                                                | Prepare a new workspace from a Lean source file, task description and optional frozen pack                               |
| `bootstrap-lean-eval`                                                                | Prepare the public solver baseline and separate verifier at either pinned revision, with host-selected or explicit packs |
| `bootstrap-imo`                                                                      | Prepare an isolated workspace from a pinned Git commit and write the original contract and bootstrap receipt             |
| `check-lean`                                                                         | Compile saved Lean files, verify the environment and elaborate closed types and expressions in an isolated snapshot      |
| `auto-library --phase prepare/demand/pack/usage/inspect`                             | Freeze a planner and prover, capture a gap, select modules, report their use and read saved builds                       |
| `library-pack extract/upstream/inspect`                                              | Extract reusable modules from a run commit, backport selected source files or inspect an existing pack                   |
| `library-catalog build/inspect/search/select`                                        | Build versioned catalogs, query releases and write the selected library pack and lock file                               |
| `library search/get/request`                                                         | Read the pinned catalog, rank interfaces, page through sources, and queue installation requests for the host             |
| `search-lean`                                                                        | Search verified package sources by name or goal, with ranked, bounded results and signed index reuse                     |
| `freeze-retrieval`                                                                   | Capture the allowed Lean source files and write a manifest with their sizes and digests                                  |
| `check-finite`                                                                       | Exhaustive finite Boolean replay, advisory witnesses, input digest and incomplete exit code                              |
| `knowledge build/enrich/pack/search/get/source/finding/dependencies/consumers/stats` | Build and page through saved catalogs, run Lean enrichment and verify each object against the active host library        |
| `kernel-certificate`                                                                 | Generate, print or write chunked Lean modules; generated source remains unchecked until Lean verifies it                 |
| `continuation read/search`                                                           | Read pinned historical material in UTF-16 pages and rank passages for one or more queries within the same output budget  |
| `declarations`                                                                       | Search a saved index or read an exact declaration; rank, type previews, byte budget and omissions                        |
| `checkpoint`                                                                         | Append a host-requested acknowledgment to a worker journal; queuing is not host acceptance                               |
| `list-lean-eval`                                                                     | Read the pinned Git checkout and check its files before indexing; `--leaderboard` additionally uses curl                 |
| `summarize`                                                                          | Read saved receipts and write the existing report format with its digest                                                 |
| `hub`                                                                                | Log in, export and validate HuggingMath bundles, and preview, apply or record imports                                    |
| `first-proof`                                                                        | Prepare frozen cases, verify review records and report target-by-target offline evidence                                 |
| `compare` and `sample-putnam`                                                        | Publish and check historical reports from frozen plans, knowledge archives and run receipts                              |
| `web-funnel` (separate binary)                                                       | Aggregate operator report in JSON or Chinese text; does not run the Web service                                          |

`check-lean --file` compiles the requested files and their local dependencies. It supports candidate references. Adding `--type` and `--context` runs a query in a private proof-erased snapshot, and `--expression` checks a term against that type. Mapped workers compile inside their existing sandbox. The host uses a Linux namespace or the configured container backend. Rust holds the lease for sealed packages, captures Lean output and saves the advisory records.

`check-lean --health` checks the pinned compiler and holds the sealed package lease for the duration of the probe. Use either `--workspace` for a Lean project or `--worktree` for a worker directory.

`run check-statement` checks files from a Git commit in an offline Bubblewrap sandbox. It accepts a committed `lakefile.toml` or `lakefile.lean`. For a `lakefile.lean`, the pinned Lake executable translates the declarative settings in a separate sandbox. The check compiles the committed local imports, including modules in package and library `srcDir` directories. Install any Git dependencies under `.lake/packages` at the revisions in the committed Lake manifest. Rust verifies the tracked package files, mounts a read-only image, and records its digest in the advisory report. Statement checking allows `sorry` in proof bodies.

For a statement that needs a custom Lake prerequisite, pass `--lake-build TARGET` for each target. Rust runs `lake build` with the committed configuration before elaborating the requested files. Targets can read the committed Lean sources and Lake configuration and write artifacts under `.lake` in the disposable snapshot. The JSON report lists the requested targets and records the build phase. This option applies to the standalone statement check.

With `run --workers 1 --no-explanations` and either the default Sub2API profile or a simple Codex Responses profile, Rust runs the public tutorial and supported prepared `theorem-os.lean-task.v1` problems. The native path accepts a pristine `Submission.lean` of up to 65,536 bytes, distinct ASCII declaration names, theorem and designated definition targets, and imports from the pinned toolchain's `Init`, `Std` and `Lean` modules or from an explicit frozen local library pack. A Rust-only manifest also supports the Mathlib imports described above. Host-selected library bindings and other external package environments use the frozen solver host. The standalone binary supports `run --startup-only` on prepared projects. Adding `--check-statement` saves Lean diagnostics for the original committed statement and checks frozen library modules before marking the run prepared. Rust and the source host can resume each other's standard Lean preparations.

`bootstrap-lean-task` writes the pinned Lake environment, sources, root commit and receipt. Run `bun scripts/test-native-task-bootstrap.ts` to compare the root commit and receipt bytes in all six current environments and read each host’s output with the other.

The receipt reader authenticates ordinary Lean tasks in every currently supported environment and both historical Lean 4.33 configurations. It compares the root Git tree, protected files, declaration index and optional library modules. For Lean-Eval it checks the benchmark pin, canonical statement hashes, ownership and library configuration, including the historical dependency lock. Hosted knowledge reads use the same problem identity and check the full archived catalogue before serving a page.

Rust reconstructs ordinary Lean tasks from the Git root commit, compares the receipt against the original declarations and protected files, and resumes the saved Codex thread under its turn and token limits. The proof check and the independent final evaluation each export the original and candidate in separate sandboxes. A fresh Lean kernel checks the candidate against the frozen target types and definitions. When the run uses a local library pack, the verifier reads the modules at the frozen Git revision and replays their exported declarations before checking the proof. For supported explicit Git package imports, both checks rebuild the imported modules from verified sources. Top-level `import Mathlib` uses the sealed compiled base described above.

With a manifest from `build --native-only`, Rust starts the Lead and members in separate worktrees and resumes their Codex threads from the run directory. It persists mailbox ownership and acknowledgments across recovery. Members can use `theoremos_team` to submit new helper theorems in `Submission.lean`. The host stops the contributor and independently checks the proposed declarations before the Lead can adopt them. The host checks the merged draft before accepting an adoption. Final Lean acceptance still covers every original target.

Pass `--plan-approval` to ask the Lead for a plan before assigning team work.
Read the saved version with `theorem-os inspect --run RESULT.json --format plan`, then
queue `theorem-os edit --run RESULT.json --approve-plan VERSION`. The gate waits
for approval of that exact version and remains in place across resume.

Both installed command names and `bun run math` use `bin/theorem-os`. The launcher uses the release binary in its own checkout for migrated commands. It keeps the full command list and runs the original host for other modes, including historical team runs. A checkout without a release binary uses Bun. To invoke the reference implementation explicitly, use `bun bin/math.ts`. The standalone executable under `target/release` lists its own supported modes.

The independent tutorial supports `example prepare`, `check`, `solve`, `resume` and `replay` at the package entry. Preset replay checks two bundled candidates with Lean without calling a model. Solve and resume use the configured provider and the frozen problem. The worker receives a digest-checked `math.native` and can run `check-lean` from its worktree. Historical team or custom component cases use their original host.

The native `prepare` phase freezes Codex, Claude Code, OpenCode and generic CLI builds, including their executable and configuration digests, demand and definition targets, against the validated headless build manifest. The `demand` phase authenticates the published finding against its Git commit and captures the current goal, dependency scope and typed lemma requests.

Rust reads published Auto module records in publication order and verifies their file names, source digests and dependencies. With a host configuration, `auto-library --phase pack` authenticates each record and registers the selected pack for its destination workspace. The `usage` phase reads the solution commit. Adding `--live true` includes observations from current drafts and identifies frozen modules whose bytes changed. The `inspect` phase verifies the saved request and reports its rounds, publications and recorded token use.

For Auto library `run` and `replay`, Rust selects each module and round, applies time and token limits, and checks the frozen pool and host authorization again before resuming a phase. Rust reserves module names under the shared pool lock, extracts accepted declarations from Git, and publishes the frozen record after checking its digest and reservation. Rust builds the planner input and digest from the frozen library, task and prior feedback. The Rust replay driver selects the preset planner outputs and proof candidates, verifies the recorded failed rounds and checkpoint continuation, installs the published pack into a fresh downstream workspace, and checks the resulting proof and library usage. Rust checks the module statements and frozen packs against committed sources, runs the preset proof rounds, and independently rechecks the accepted module and its downstream proof in Lean. Both replay and online builds use Rust orchestration. Online builds with a Codex planner and one independent Codex prover use the native session host. Replay runs against the pinned Lean toolchain. Resuming a finished build runs entirely in Rust and checks the build manifest, harness identity, and historical packs under the build lock. Run `bun scripts/test-native-auto-library.ts` with the release CLI and Lean 4.36.0 installed to exercise module publication, use in a second proof, and recovery after a pool record changes.

The worker image builds the restricted `theorem-os-agent` binary for its libc. All eleven worker tools dispatch directly to Rust through `math.native`. The package uses hard links for each tool and retains `math.mjs` for saved command lines. Its Rust commands run without a Bun executable or a process addon in the tool directory. `plan-validate` checks archived cooperative plans and authenticated prepared workspaces. `hub` exports and validates bundles, logs into a Hub account and stages or reconciles private imports. Its import journal preserves the batch, plan, retry key and returned file identities across an uncertain network response.

The historical `compare` and `sample-putnam` commands publish reports, retain previous evidence by digest, and check report freshness in Rust. Rust binds each stored run to the original dataset, method, provider, skill and token allowance. It verifies v1 and packed v2 knowledge catalogs and reports retained retrievals, references and proof receipts. Putnam samples authenticate each child plan and compare paired outcomes within the same problem. Both reporting phases run without Bun.

The four offline `formalize` phases run in Rust. The `prepare` phase freezes the source, build manifest, selected harness and review configuration, and writes the configured retrieval corpus and compatibility names. The `inspect` phase validates the saved request, state identity and approval evidence. If a run stopped after finishing a round and freezing its publication evidence, `formalize --phase run` verifies that evidence and publishes the artifact and prepared proof workspace in Rust. The `report` phase exports the original statement, Lean targets and matching reviewer quotations in one HTML file. Installed packages export a self-contained report, and source checkouts with built Web assets can export the interactive report. When `run` reopens a completed request, Rust takes the run lock, checks the saved environment and provider profile, verifies the artifact and authenticates the proof workspace. Rust also settles a run that has exhausted its round or time limit when no dependency image needs preparation. The `replay` phase runs the three-round addition tutorial in Rust using the sandboxed Lean worker, the preset role protocol and the same artifact and proof workspace checks as the authoring host. Native model sessions support direct and task-preserving reviews with Codex through Sub2API or a configured HTTPS Responses profile. For independent formalization, Rust derives queries from the accepted plan and sends the generator pinned Mathlib source hints. It supports lexical search, exact Lean symbol lookup, and lexical queries filtered by resolved object names. An optional older library declaration list checks the names spelled in the elaborated candidate and returns missing names to the generator for repair. Independent formalization can freeze an explicit reference with `--reference-file`, `--reference-pairs` and `--reference-provenance`. Lean checks correspondence separately from model review. Mounted project library packs, falsification, and other harnesses use the compatible package entry. Both native authoring and Rust replay freeze the role input, instructions and output schema with the same Rust code. The host checks those bytes before a correction turn, after closing the writer and when restoring a checkpoint. In the native build, Rust generates the formalization query, runs Lean in the compiler sandbox, validates the exported binders, kernel terms and structures, freezes the compilation record and creates the proof workspace.

The `evaluate-formalization` CLI prepares, reviews, and scores blind bundles in Rust. Preparation freezes reviewer inputs separately from labels and references, and scoring compares saved decisions with the original labels. For Codex through Sub2API or an HTTPS Responses profile, Rust starts isolated roles for direct v1 and structured v2 review. New model runs default to v2. Rust constructs proof-erased Lean observations, checks task fidelity, and starts independent backtranslation and recheck roles when the review needs them. A completed unavailable observation produces an unknown decision. Reviewers can correct invalid structured output in the same thread, with recorded cumulative usage. Rust revalidates frozen inputs, observations, and receipts when reopening a run, so a role with a valid receipt does not need another model turn. Preset v1 and v2 replay remains available. Historical Lean 4.8 reviews and providers outside the native role host use the Bun compatibility path.

The six `first-proof` phases run through the Rust CLI. It checks the ten pinned Git blobs, validates coverage and review inputs, freezes an approved case with its original TeX, and binds archived S3 receipts to every original target. Rust authenticates the complete archived formalization evidence when it imports or reopens a model-reviewed case. Reports count a prepared case as attempted only after a recorded solver turn.

The continuation parity test compares the release binary with the TypeScript CLI on the same frozen snapshots. Cases cover Chinese and Unicode text, multiple query rankings, byte limits and damaged or replaced files. To build and exercise the worker bundle locally:

```sh
bun install --frozen-lockfile
cargo test --locked --workspace --all-targets
THEOREMOS_TEST_BUN_PARITY=1 cargo test --locked --test web_funnel
cargo test --locked --test declarations -- --ignored
cargo build --locked --release --bins
bun scripts/test-native-continuation.ts
bun scripts/test-native-library.ts
bun scripts/test-native-library-catalog.ts
bun scripts/test-native-library-pack.ts
bun scripts/test-native-knowledge.ts
bun scripts/test-native-knowledge-pages.ts
bun scripts/test-native-lean-source.ts
bun scripts/test-native-retrieval.ts
bun scripts/test-native-health.ts
bun scripts/generate-native-archive-schema.ts --check
bun scripts/test-native-edit.ts
THEOREMOS_TEST_AGENT_BINARY="$PWD/target/release/theorem-os-agent" bunx vitest run tests/agentTools.test.ts
```

## Linux process supervision and Codex

The Rust addon delivers TERM and KILL to owned detached child groups, checks PID namespace identities and collects surviving session members after a tracked child exits. It frames Codex app-server messages, matches replies to outstanding requests and attributes early output to the turn acknowledged by Codex. Rust starts the app-server directly or through Bubblewrap, passes the pinned package descriptors into the sealed role, and manages the protocol pipes. For an isolated writer it reads the namespace identity from Bubblewrap and checks that the namespace and Linux session have both stopped. The TypeScript host still handles session callbacks and timers. Linux pidfd support is required for native signal delivery.

Rust validates the default Sub2API Responses request before loading the host credential or opening an upstream connection. It admits only the configured model, effort and supported stateless request shape. Rust sends the request to `127.0.0.1:8080`, decompresses the response, redacts the host credential and tracks terminal usage in streamed and ordinary bodies. The addon provides the same validation, credential loading, upstream client and usage observer to the hosted workflows. Bun still owns scheduling for those workflows and handles other upstream protocols.

For independent native runs, the CLI also owns the private loopback listener and the S1 request ledger. It saves a pending receipt before sending the request, records the settlement before exposing the completed response and stops new requests when a finite budget is exhausted or usage is missing. On resume it marks any pending receipt as interrupted. Codex receives a disposable relay capability. The runtime profile lives beside the run archive and does not write to the configured provider profile.

Released formalization and proof explanation workflows use the Rust role launcher inside Bubblewrap. It forwards the allowed model route and the private control socket and carries the child process exit status back to the host. The hosted workflow still decides which roles to run.

The worker image builds the addon for its own libc and enables it for the worker entrypoint and headless bundles. The original TypeScript source entrypoints are available in development checkouts. To compile and test a native headless bundle locally, from the checkout on Linux:

```sh
cargo build --locked --release -p theoremos-process
./target/release/theorem-os build --native-process "$PWD/target/release/libtheoremos_process.so" --state-root "$PWD/../theoremos-native-build-state"
bun scripts/test-native-process.ts
bun scripts/test-native-build.ts
```

Keep `theoremos-process.node` beside the built JavaScript. Each native bundle checks its embedded digest before loading the addon. The worker source entrypoint gets the same digest from the image build. The test exercises an offline Codex conversation, cancellation, stop receipts and addon loading under Node and Bun. The namespace test requires a host that permits Bubblewrap user and PID namespaces:

```sh
cargo test --locked -p theoremos-process
cargo test --locked -p theoremos-supervision reaps_an_owned_namespace_init -- --ignored
```

## Scheduling and recovery

Rust parses the solver command line, applies resource limits and checks resumed settings against the frozen run. Run `bun scripts/test-native-run-options.ts` to compare the release addon with the source host. Rust calculates token budget status from recorded usage, applies retry and cooldown rules, and selects which saved proof checkpoint to resume. With a finite token limit, an exhausted budget or missing final usage blocks new requests. The host rechecks the frozen source and receipt identity before it reuses a successful proof check.

The recovery test kills a disposable solver process at 12 points, including before and after request acknowledgment, after helper verification, and after the original proof has passed. The second process reads the saved state using the same native build. Run the test on a Linux host with Bubblewrap and the standard fixture's Lean 4.33.0 toolchain installed.

```sh
THEOREMOS_TEST_PROCESS_ADDON="$PWD/target/release/libtheoremos_process.so" bunx vitest run tests/skillProcessRecovery.test.ts
```

## Research loop, run archives and final acceptance

In a native build, Rust selects each next step in the Lead loop. Plan approval and recovery precede admission to another model turn. A planning response, rejected source or saved helper returns the Lead to the start of the loop. A candidate ready for a whole-proof check goes to verification. The independent tutorial and supported standard Lean tasks run these steps in Rust. Team runs use the Rust scheduler and frozen Bun host described above.

For cooperative proofs, Rust derives declaration changes from committed Lean sources, preserves scoped names and attached documentation, and merges checked edits against the current source. A complete delivery can copy the original bytes only when all owned files match the seed and every declaration change and authorized import matches the delivery. Concurrent changes use declaration-level merging. Conditional consumers can move past declarations in the same context to follow their checked inputs. Missing edits and missing insertion anchors remain distinct for recovery. Rust indexes scoped declarations, local opens and notation in the full proof source. It resolves named and receiver-field references, propagates removed dependencies and writes the projected files for Lean. It also prepares the compact projection used to check a helper. A Rust snapshot now selects retained goals, class instances, scoped syntax and possible source dependencies for each helper. It checks frozen definition targets and the exact versions of assumed inputs, builds dependency hints and renders the full or compact source for Lean. Dependency hints bind the source commit and declaration digests. Fresh Lean checks still decide acceptance. The hosted solver schedules those checks, including rechecks of recovered helpers.

Rust reads and atomically replaces the S1 run state file. It checks file identity on read, syncs the replacement and its directory, and returns the written inode identity for subsequent saves. Both runtimes use the same archive schema and JSON encoding. To check that each runtime can read the other's records, run `bun scripts/test-native-archive.ts` after building the release addon.

For S3, Rust checks the integrated commit and source digest against the candidate receipt and selects the local Lean, external command or official comparator gate. The host invokes Git through the Rust subprocess runner and launches Lean and the selected comparator in the existing environments. The end-to-end replay uses the tutorial's offline session and real Lean 4.36.0. It checks the final run records and exit codes for acceptance, external rejection, an unavailable evaluator and a timeout. It also resumes a completed run and checks that changing its frozen effort is rejected.

```sh
cargo build --locked --release -p theoremos-process
bun scripts/test-native-solver.ts
```

For Lean-Eval, the process addon checks the public config, hole metadata, Lean headers in Challenge and Submission, namespace ownership, Lake targets and pinned toolchain text. Run `bun scripts/test-native-lean-eval.ts` to compare accepted and rejected bindings. Pass a public Lean-Eval checkout to compare its generated projects as well. The Rust CLI prepares current and historical workspaces with separate source and verifier worktrees, certificate and theory slots, and optional library packs. Rust resolves `THEOREMOS_LIBRARY_HOST_CONFIG` against the task and pinned benchmark revision. It checks modern and legacy releases, the Lake dependency lock and transitive exclusions, and records the selection in the receipt and baseline commit. Run `bun scripts/test-native-eval-bootstrap.ts CHECKOUT` to compare both pinned baseline commits, recovery receipts, verifier manifests and installed modules using an offline leaderboard. The checkout must contain both benchmark commits.

Rust binds each Lean receipt to its commit, theorem, source file and statement digests. A batch of several targets must also have distinct receipt and check IDs and match the original request order. Rust probes the pinned compiler in the project environment, parses import spans and calculates the build order and digests of local Lean modules. It checks all candidate source roots for excluded imports before verification. Rust decodes Lean's JSON diagnostics and its older text format, including source locations and unsolved goals.

For project-local builds, Rust verifies the files Lean wrote, signs the persistent module cache and checks each artifact before restoring it. Cache keys, signatures and file names are shared with older builds. Official proof checks rebuild from committed sources.

Rust verifies the sealed package mount and metadata against the current project configuration, acquires the lease from its Unix socket, and releases it after use. In a native build, Rust reads the frozen mathematics environment, selects tool settings and strips credentials from the projection used in a proof run.

Formalization evidence readers authenticate the compiler diagnostics, original source, target context, and the exact inspector program for each historical protocol. The shared Rust reader supports the v1 independent review, v2 planned review, v3 structured review and v4 compiler-only evidence. It checks each role's input, output, thread and configuration, source quotes, kernel expressions and recorded statement types. It also validates frozen exemplars for both planning and generation, name compatibility and falsification configurations, and the identity and sources of imported libraries. For retrieval it reconstructs the lexical queries, symbol requests, origins, ranks and results. Fidelity reviews bind each original fragment and Lean binder to the frozen candidate and verify their reference receipts against the original comparison program. Rust reads these archives without launching Bun. First Proof uses the same reader before applying its own independent-review requirement.

## Web service

The Web image starts `theoremos-web`. Rust listens on the configured port, issues session and CSRF cookies, records activity, renews sessions and handles logout. It serves `GET /api/session`, `/api/session?runs`, the run list with ETags and the run change event stream using persisted sessions and the account and run information supplied by the workbench. Rust also handles community display names, agent tokens, task claims and releases, first-pass receipts and recovery after restart. The listener authorizes and validates community publication and submission requests. It journals the records and indexes, consumes the proof queue and stores the verdict, points and activity together. A dedicated private Unix socket sends the frozen Lean input to the workbench for source review and sandbox checking. After a restart Rust replays incomplete writes and rechecks pending submissions. It also serves run details, observations, event and action pages, snapshots, share links, historical source and check receipts, command and guidance receipts, v2 evidence downloads and digest-verified saved archives for the authenticated owner. The Rust listener builds the proof outline and exports the local verification ZIP from the saved original source, candidate and evaluator report. The Rust trajectory index reads mathematical events and observation frames in bounded batches. Its page and version endpoints retain plan changes, source revisions and individual check receipts. Run creation and cancellation use the Rust listener for session, CSRF, ownership and maintenance checks. The Rust job backend computes request identities, queue limits and FIFO slots, creates the initial record, persists run summaries and events, and applies cancellation. The private Bun dispatcher resolves provider keys, quotas and research assets. The Rust proof supervisor creates and starts the Docker container, sends the request over private stdin and captures the last checkpoint on cancellation. If Docker attach disconnects, Rust waits for the worker and replays its saved receipts before removing the container and volumes. The dispatcher validates live and recovered messages and tracks the execution deadline. Rust inspects worker image capabilities, delivers plan approvals and checkpoint requests, and runs Lean statement prechecks in disposable networkless containers. Inside the worker image, `theoremos-web-check` writes the frozen files and invokes Lean directly to compile the required modules, source and candidate query. This check requires only its Rust binary and the Lean toolchain at runtime. The workbench builds the candidate query and grants its target receipt only after a successful compiler exit and a matching Lean information message. Direct Bun development runs still use the Bun supervisor unless configured with `THEOREMOS_WEB_DOCKER_HOST`. Rust also starts and removes the separate containers for formalization, background audits, proof explanations and TeX compilation. Before Lean compiles a generated formalization, Rust checks its declarations, extracts and hashes the theorem targets, and erases proof bodies and comments while preserving definitions. The background audit worker then uses Rust to freeze the reviewer’s files, bind the sandbox receipt to those files and the pinned toolchain, and prepare the model turn. After the writer closes, Rust checks the submitted review and its exact quotations against the original statement and compiled Lean types, stores the result, and verifies its digest on resume. Bun opens the isolated model session, forwards requests and usage, and checks the result against the upstream compiler evidence. The other language workers and the PDF and TeX response decoder still run in Bun. The dispatcher publishes current run views to the session registry. Rust handles the home-page login redirect, password login and changes, email challenges, signup, consent, account preferences and encrypted provider keys. The listener creates and verifies login codes and delivers them through SMTP or SMTPS. Deployments using additional Nodemailer options send the mail through the private backend, while Rust owns the browser challenge. Other dynamic workbench routes use Bun over a private Unix socket. `theoremos-web --public-only` serves built pages, tasks and accepted community submissions without a Bun process. Rust also serves the community overview, task, submission and signed-in profile reads as well as shared snapshots, applying the visibility rules to saved records. The `theoremos-web-assets` binary builds the versioned workbench assets, content hashes and compressed files. Running `bun run build:web` in a checkout requires Cargo or `THEOREMOS_WEB_ASSETS_BIN` pointing to that binary.

The Rust listener serves the health, readiness and product status endpoints. It reports the public build identity and checks the worker image, maintenance state and available disk space. It also serves signed-in knowledge catalog lists, search and detail pages directly from the owner's pinned files. It checks the packed manifest and reads declaration metadata, sources, dependencies, consumers and advisory findings through the same Rust library as the CLI. Catalog publication still uses the workbench host.

The listener reads the packaged team profile catalog and serves the module registry and private module plans. Rust validates and saves module plans using the same version identity as the comparison CLI. It checks the session again before writing and rejects edits based on an older version.

Rust serves the administrator's operations panel and maintenance toggle. It checks the session and administrator role, and requires CSRF authentication for changes. The worker dispatcher publishes slot counts and queue times for research, formalization, proof explanations, prechecks, chat and paper jobs. Rust computes the statistics, reads disk and worker status, and combines mail failure counters. The dispatcher remains responsible for running the queues.

The Rust listener serves the administrator's account overview, manages the file-backed signup allowlist, and updates account restrictions. Blocking an account revokes its sessions and event streams immediately. The dispatcher stops outstanding work. If it is unavailable, the listener retains the restriction and records the pending cleanup for retry.

With the release binary and the repository dependencies installed, run `bun scripts/test-native-web.ts` to verify public and authenticated HTTP behavior, including cookies, writes and streamed responses. After `bun run build:web`, add `--browser` to exercise the public pages in Chromium.

## Remaining runtime

The preset addition replay runs from the Rust binary and the pinned Lean toolchain. It needs no JavaScript dependencies or previously built solver bundle. For an independent tutorial with the default Sub2API profile or a simple Responses profile, use `theorem-os example prepare --native-only --dir DIR` and then `example check`, `example solve` or `example resume`. `theorem-os build --native-only` makes the same kind of manifest for supported single-module runs, including teams, and the offline formalization tutorial. Native proof runs with the default Sub2API profile can generate explanations after acceptance. The solver reads the accepted Lean source and local library modules from the checked Git commit. Each target has a separate explanation archive. Resume reuses approved explanations and continues unfinished ones. Set `--explanation-language zh|en` to select the language or `--no-explanations` to skip generation. The tutorial command keeps its proof-only defaults. A manifest binds the exact Rust binary, so keep that binary to resume the run.

For proof explanations, `informalize --phase prepare` freezes the root proof and its local imports in Rust. Rust binds the selected writer and auditors to their model configuration and computes the declaration batches. The shared evidence reader reconstructs each saved auditor input, verifies its source quotations, goal verdicts and citations, and regenerates the approved Chinese or English Markdown. The standalone `inspect` phase reports missing, approved or invalid artifacts. Reopening an approved run verifies the saved request, environment, provider profile and artifact under the run lock. The `report` phase exports an offline HTML file with the archived proof, explanation, reviewer comments and links to Lean source positions. When a formalization is bound to the proof, the report also shows the original problem and its corresponding declarations. When every explanation batch has a saved approval, Rust verifies the writer and auditor evidence and publishes the Markdown and JSON archive under the run lock. If publication stopped after the archive was written, Rust verifies and reuses it. The native CLI extracts the Lean outline and runs Codex writer and auditor sessions with the Sub2API profile. Requests using other harnesses can use the compatible package entry.

The standalone Rust `continuation-seed` imports the canonical Git sources and advisory worker drafts into an idle run. It freezes attachments, preserves shared member notes and strips private session history from inherited diagnostics. Imports without helper declarations run entirely in Rust. Rust compiles local modules in isolation, checks the expected type of each helper with Lean and publishes fresh declaration receipts. Projects without a Lake configuration can use the compiler directly when they have no external dependencies. Rust verifies the manifest's Git revisions in the local `.lake/packages` tree or in a cache root from the frozen environment. It seals those packages in a read-only SquashFS image for the compiler and retries failed batches one declaration at a time. Projects that declare dependencies without a Lake configuration or lack a compatible cache use the solver bundle through the package entry. Input selection happens before the destination is modified.

To reuse a previous run in the installed CLI, prepare a fresh single-agent destination with `run --startup-only` for the same frozen task. Pass the old and new results to `continuation-seed --source-run OLD_RESULT --run NEW_RESULT --build-manifest NEW_MANIFEST`. Repeat the command if the import is interrupted. Resume the destination with `run --resume` and the original destination options. Rust checks the completed import receipt and immutable attachments before dispatch, and the solver can search the imported drafts. The usual independent Lean evaluation decides final acceptance.

The native host CLI fully implements 28 of the 35 entries in `bin/math.ts`, including all 11 worker commands. The seven commands with partial Rust support are `run`, `example`, `continuation-seed`, `auto-library`, `informalize`, `formalize` and `evaluate-formalization`. The native `component init` creates a Rust ordering module. `component check` compiles it with rustc and runs a local contract fixture. Existing TypeScript components use their pinned historical version. The Rust CLI runs a Rust child process to construct, mount and lease SquashFS dependency images with the installed filesystem tools. The older host still uses the Python helper. Both use the same cache format and can reuse each other's images.

The standalone `inspect` command exports the versioned plan, JSON and Markdown for independent, cooperative and agent-team archives. It binds results to their state, reads a bounded journal prefix, verifies frozen continuation and declaration records, and reconstructs obligations, usage and contributions. For native teams, it checks the archived delivery and the corresponding Git versions before attributing a declaration to a target. `recover --snapshot` verifies the manifest, imports the filtered Git history, reconstructs worker drafts and records which helpers need fresh checks. `recover --recheck` reopens the fixed sources, independently checks helpers with Lean, and records the new receipts. Both recovery modes run without Bun. The full solver, online formalization workflows, several authenticated Web routes and the interactive browser client still depend on TypeScript.
