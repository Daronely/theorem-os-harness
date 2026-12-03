# Install the TheoremOS Linux CLI

Download the `linux-cli-x86_64` artifact from a successful **Rust Linux CLI** run
in [GitHub Actions](https://github.com/HuggingMath/theorem-os/actions/workflows/rust-linux.yml).
The package targets x86-64 Linux with glibc and is tested on Ubuntu 24.04.
Extract the Actions artifact first, then verify and unpack its tarball.

```sh
sha256sum -c theorem-os-x86_64-linux-gnu-*.tar.gz.sha256
tar -xzf theorem-os-x86_64-linux-gnu-*.tar.gz
cd theorem-os-x86_64-linux-gnu-*/
./bin/theorem-os --help
```

Keep the extracted directory and add its `bin` directory to `PATH` if desired.
For the offline smoke test, install Git, Bubblewrap and Lean 4.36.0 with Elan,
then use a fresh directory.

```sh
./bin/theorem-os example replay --dir ./replay
```

Use `./bin/theorem-os example prepare --dir ./tutorial` to prepare a new
single-agent tutorial. The installed CLI creates a Rust build manifest for the
tutorial and saves it with the case.

Single-agent online runs also need Codex and a provider profile. Teams need the
patched TheoremOS Codex backend. Build it from its pinned source, keep `codex`
and `codex-code-mode-host` together, and select its `codex` executable with
`--codex /absolute/path/to/codex`. See the [backend build instructions](https://github.com/HuggingMath/theorem-os/blob/main/scripts/codex-backend/README.md).

Mathlib tasks need the locked packages for their Lean environment. Install
Bubblewrap and FUSE support (`squashfuse`, `squashfs-tools`, `fuse3` on Ubuntu)
for the independent verifier. The source revision for each CLI package is in
`SOURCE` alongside the binaries. See the
[migration guide](https://github.com/HuggingMath/theorem-os/blob/migration/rust/docs/rust-migration.md)
for preparing problems, choosing a provider and resuming runs.
