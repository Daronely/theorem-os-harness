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
The installed `formalize --phase report` and `informalize --phase report`
commands export self-contained HTML with Lean source and links to its lines.
For the offline smoke test, install Git, Bubblewrap and Lean 4.36.0 with Elan,
then use a fresh directory.

```sh
./bin/theorem-os example replay --dir ./replay
```

Use `./bin/theorem-os example prepare --dir ./tutorial` to prepare a new
single-agent tutorial. The installed CLI creates a Rust build manifest for the
tutorial and saves it with the case.
Add `--agent-team 2` to prepare a team tutorial. Set `--codex` to the team
backend described below, run `example check --dir ./tutorial` to preflight the
tutorial, then start from that checkpoint with `example resume --dir ./tutorial`.

Single-agent online runs also need Codex and a provider profile. For teams,
download `codex-backend-linux-x86_64` from a successful
[Codex Backend Linux run](https://github.com/HuggingMath/theorem-os/actions/workflows/codex-backend-linux.yml).
The backend archive contains both executables and their build record. Extract
the Actions artifact, then verify and unpack its tarball.

```sh
sha256sum -c theoremos-codex-backend-x86_64-linux-gnu-*.tar.gz.sha256
tar -xzf theoremos-codex-backend-x86_64-linux-gnu-*.tar.gz
```

Keep `bin/codex` and `bin/codex-code-mode-host` together. Select the extracted
`bin/codex` with `--codex /absolute/path/to/bin/codex`. On Ubuntu 24.04, the
backend uses the system OpenSSL 3 libraries (`libssl3t64`). You can also build
the backend from its pinned source using the
[backend build instructions](https://github.com/HuggingMath/theorem-os/blob/main/scripts/codex-backend/README.md).

Mathlib tasks need the locked packages for their Lean environment. Install
Bubblewrap and FUSE support (`squashfuse`, `squashfs-tools`, `fuse3` on Ubuntu)
for the independent verifier. The source revision for each CLI package is in
`SOURCE` alongside the binaries. See the
[migration guide](https://github.com/HuggingMath/theorem-os/blob/main/docs/rust-migration.md)
for preparing problems, choosing a provider and resuming runs.

The installed CLI accepts HTTPS Responses profiles for an explicitly configured
model. Create a Codex profile directory with this `config.toml` and supply the
bearer token in the host environment under the name configured in `env_key`.
The `web_provider` profile also works with `THEOREMOS_PROVIDER_API_KEY`.
Set `CODEX_HOME` to the profile or pass `--profile` to commands that accept it.
Use the configured model name when invoking the CLI.

```toml
model = "your-model"
model_provider = "my_responses"

[model_providers.my_responses]
name = "HTTPS Responses"
base_url = "https://provider.example/v1"
wire_api = "responses"
env_key = "MY_RESPONSES_API_KEY"
```

The host sends requests to the configured HTTPS endpoint and keeps the bearer
token outside the model worker. Use a Responses service that supports the
selected reasoning effort and Codex tool calls. Online teams also require a
model with Codex multi-agent v2 support.
