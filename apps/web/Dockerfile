FROM oven/bun:1.4.0 AS bun
FROM docker:29-cli AS docker-cli
FROM node:22-bookworm-slim AS node

FROM rust:1.99.1-bookworm AS native-source
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY rust/ rust/
COPY src/math/runtimeEnvironmentKeys.json src/math/informalizationLabels.json src/math/
COPY apps/web/verification-readme.json apps/web/verification-readme.json
COPY bin/formalize-help.txt bin/math-help.txt bin/
COPY src/math/mathlibTheoremAliasData.json src/math/mathSearchConceptData.json src/math/mathlibAdditiveData.json src/math/
COPY resources/ resources/
COPY skills/theoremos-research/ skills/theoremos-research/

FROM native-source AS native-agent-tools
RUN --mount=type=cache,id=theoremos-crates-registry,target=/usr/local/cargo/registry,sharing=locked \
    cargo build --locked --release --bin theorem-os \
    && cargo build --locked --release -p theoremos-web --bin theoremos-web-check \
    && cargo build --locked --release -p theoremos-lean --bin theoremos-prepare-mathlib --bin theoremos-build-proof-seed \
    && cargo build --locked --release -p theoremos-library --bin theoremos-prepare-web-library

FROM native-agent-tools AS compatibility-agent-tools
RUN --mount=type=cache,id=theoremos-crates-registry,target=/usr/local/cargo/registry,sharing=locked \
    cargo build --locked --release --bin theorem-os-agent \
    && cargo build --locked --release -p theoremos-process

# Compile against the worker's libc; a binary from the development host may
# require a newer glibc even when the Codex source and architecture match.
FROM rust:1.99.1-bookworm AS codex-backend
RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 curl cmake pkg-config libssl-dev libcap-dev libasound2-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY scripts/build-codex-backend.sh scripts/build-codex-backend.sh
COPY scripts/codex-backend/ scripts/codex-backend/
ARG CODEX_BUILD_JOBS=4
RUN --mount=type=cache,id=theoremos-codex-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=theoremos-codex-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=theoremos-bookworm-codex-target,target=/build/artifacts/target,sharing=locked \
    bash scripts/build-codex-backend.sh --source /build/upstream --downloads /build/downloads \
      --output /build/artifacts --jobs "$CODEX_BUILD_JOBS"

FROM node AS base
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git python3 util-linux bubblewrap elan \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /opt/theorem-os
COPY package.json bun.lock tsconfig.json extraction.json ./
RUN bun install --frozen-lockfile

FROM base AS source
COPY bin ./bin
COPY src ./src
COPY scripts ./scripts
COPY skills ./skills
COPY resources ./resources
COPY apps ./apps
COPY rust/web/community-limits.json rust/web/trajectory.json ./rust/web/
COPY docs/assets ./docs/assets
COPY LICENSE NOTICE CITATION.cff ./
COPY LICENSES ./LICENSES
COPY third_party ./third_party

# A small, independent image for untrusted LaTeX snapshots. It deliberately has no project source or network client.
FROM debian:bookworm-slim AS tex
ARG THEOREMOS_SOURCE_COMMIT=unknown
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates fontconfig latexmk python3 texlive-fonts-recommended \
    texlive-latex-recommended texlive-xetex \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home --home-dir /work --shell /usr/sbin/nologin theorem \
    && chmod 0700 /work
ENV HOME=/tmp TEXMFCONFIG=/tmp/texmf-config TEXMFVAR=/tmp/texmf-var XDG_CACHE_HOME=/tmp/cache
WORKDIR /work
USER 10001:10001
LABEL org.opencontainers.image.revision=$THEOREMOS_SOURCE_COMMIT
ENTRYPOINT ["sh"]

FROM debian:bookworm-slim AS worker-system
RUN apt-get -o Acquire::Retries=3 update && apt-get install -y --no-install-recommends \
    bubblewrap build-essential ca-certificates curl fuse3 git libssl3 python3 squashfuse squashfs-tools util-linux \
    && rm -rf /var/lib/apt/lists/* \
    && install -d -o 10001 -g 10001 -m 0700 /work /var/theoremos-proof \
    && chown 10001:10001 /var/tmp && chmod 0700 /var/tmp
WORKDIR /opt/theorem-os

FROM worker-system AS worker-tools
ENV ELAN_HOME=/opt/elan \
    PATH=/opt/elan/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin \
    HOME=/work/home \
    DEEPSCIENTIST_MATH_SANDBOX_BACKEND=bwrap \
    DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS=/opt/elan
COPY scripts/install-elan.sh ./scripts/install-elan.sh
RUN sh scripts/install-elan.sh \
    && elan toolchain install leanprover/lean4:v4.36.0 \
    && chmod -R a+rX /opt/elan

FROM worker-tools AS worker-mathlib
RUN --mount=type=cache,id=theoremos-mathlib-v4.36.0,target=/var/cache/theoremos-mathlib,sharing=locked \
    --mount=type=bind,from=native-agent-tools,source=/build/target/release/theoremos-prepare-mathlib,target=/usr/local/bin/theoremos-prepare-mathlib \
    MATHLIB_CACHE_DIR=/var/cache/theoremos-mathlib theoremos-prepare-mathlib \
    && for package in /opt/theoremos-mathlib/.lake/packages/*; do \
         git -C "$package" clean -ffdx -- . ':(exclude).lake' \
         && git -C "$package" diff --quiet HEAD || exit 1; \
       done \
    && chmod -R a+rX /opt/theoremos-mathlib
FROM worker-mathlib AS worker-artifacts
ENV TMPDIR=/tmp \
    PATH=/opt/elan/toolchains/leanprover--lean4---v4.36.0/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin \
    DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS=/opt/elan/toolchains/leanprover--lean4---v4.36.0 \
    DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS=/opt/theoremos-mathlib/.lake/packages
COPY resources/theorem-os-library/release ./resources/theorem-os-library/release
RUN --mount=type=bind,from=native-agent-tools,source=/build/target/release/theoremos-prepare-web-library,target=/usr/local/bin/theoremos-prepare-web-library \
    --mount=type=bind,from=native-agent-tools,source=/build/target/release/theoremos-build-proof-seed,target=/usr/local/bin/theoremos-build-proof-seed \
    theoremos-prepare-web-library \
    && chmod -R a+rX /opt/theoremos-library \
    && theoremos-build-proof-seed --project /opt/theoremos-mathlib \
       --packages /opt/theoremos-mathlib/.lake/packages --out /opt/theoremos-proof-environment-seed \
    && theoremos-build-proof-seed --project /opt/theoremos-mathlib \
       --packages /opt/theoremos-mathlib/.lake/packages --out /opt/theoremos-proof-source-seed --sources-only \
    && for package in /opt/theoremos-mathlib/.lake/packages/*; do \
         chown 10001:10001 "$package" "$package/.git" || exit 1; \
       done
ENV DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED=/opt/theoremos-proof-environment-seed/manifest.json
ENV DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SOURCE_SEED=/opt/theoremos-proof-source-seed/manifest.json

FROM worker-artifacts AS worker-compatibility
COPY --from=source /opt/theorem-os /opt/theorem-os
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules/npm /usr/local/lib/node_modules/npm
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && npm install --global @openai/codex@0.172.0 \
    && bun scripts/build-pantograph.ts /opt/theoremos-pantograph
COPY --from=native-agent-tools /build/target/release/theoremos-web-check /usr/local/libexec/theoremos-web-check
COPY --from=native-agent-tools /build/target/release/theorem-os /usr/local/bin/theorem-os
COPY --from=compatibility-agent-tools /build/target/release/theorem-os-agent /usr/local/libexec/theorem-os-agent
# Use the installed binaries directly: the verifier mounts the toolchain read-only.
# Agent shells cannot read /opt/theorem-os or /opt/runtime-state; they run the bundled commands instead.
RUN --mount=type=bind,from=compatibility-agent-tools,source=/build/target/release/libtheoremos_process.so,target=/opt/theoremos-process.so \
    theorem-os build --root /opt/theorem-os --state-root /opt/runtime-state --native-process /opt/theoremos-process.so > /opt/theoremos-build.json \
    && theorem-os build --native-only --root /opt/theorem-os --state-root /opt/runtime-state > /opt/theoremos-native-build.json \
    && bun scripts/build-agent-tools.ts --out /opt/theoremos-agent-tools --rust-tools /usr/local/libexec/theorem-os-agent --native-process /opt/theoremos-process.so > /dev/null \
    && chmod -R a+rX /opt/runtime-state /opt/theoremos-agent-tools \
    && chmod 0555 apps/web/worker-entrypoint.sh
# The source commit this image was built from (scripts/web-deploy-record.sh records it with the image digests).
ARG THEOREMOS_SOURCE_COMMIT=unknown
LABEL org.opencontainers.image.revision=$THEOREMOS_SOURCE_COMMIT
ENV THEOREMOS_SOURCE_COMMIT=$THEOREMOS_SOURCE_COMMIT
COPY --from=codex-backend /build/artifacts/bin/codex /opt/theoremos-codex-backend/codex
COPY --from=codex-backend /build/artifacts/bin/codex-code-mode-host /opt/theoremos-codex-backend/codex-code-mode-host
ENV THEOREMOS_CODEX_BACKEND_EXECUTABLE=/opt/theoremos-codex-backend/codex
USER 10001:10001
RUN timeout 30s python3 scripts/codex-backend/check-capabilities.py "$THEOREMOS_CODEX_BACKEND_EXECUTABLE"
LABEL org.theoremos.native-agent-control=v1
LABEL org.theoremos.native-team-workflow=v1
LABEL org.theoremos.team-profile-preferences=v1
LABEL org.theoremos.team-expert-cards=v1
LABEL org.theoremos.rust-proof-inputs=v5
LABEL org.theoremos.worker-control=v1
ENTRYPOINT ["/opt/theorem-os/apps/web/worker-entrypoint.sh"]

FROM worker-system AS worker-native
COPY --from=worker-artifacts /opt/elan/toolchains /opt/elan/toolchains
COPY --from=worker-artifacts /opt/theoremos-mathlib/.lake/packages /opt/theoremos-mathlib/.lake/packages
COPY --from=worker-artifacts /opt/theoremos-library /opt/theoremos-library
COPY --from=worker-artifacts /opt/theoremos-library/release /opt/theorem-os/resources/theorem-os-library/release
COPY --from=worker-artifacts /opt/theoremos-proof-environment-seed /opt/theoremos-proof-environment-seed
COPY --from=worker-artifacts /opt/theoremos-proof-source-seed /opt/theoremos-proof-source-seed
COPY --from=native-agent-tools /build/target/release/theoremos-web-check /usr/local/libexec/theoremos-web-check
# The CLI derives its standalone root from the canonical executable path.
COPY --from=native-agent-tools /build/target/release/theorem-os /opt/theorem-os/theorem-os
COPY --from=codex-backend /build/artifacts/bin/codex /opt/theoremos-codex-backend/codex
COPY --from=codex-backend /build/artifacts/bin/codex-code-mode-host /opt/theoremos-codex-backend/codex-code-mode-host
COPY --chmod=0555 apps/web/worker-entrypoint.sh /opt/theorem-os/apps/web/worker-entrypoint.sh
COPY LICENSE NOTICE /opt/theorem-os/
ENV ELAN_HOME=/opt/elan \
    PATH=/opt/elan/toolchains/leanprover--lean4---v4.36.0/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin \
    HOME=/work/home \
    TMPDIR=/tmp \
    DEEPSCIENTIST_MATH_SANDBOX_BACKEND=bwrap \
    DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS=/opt/elan/toolchains/leanprover--lean4---v4.36.0 \
    DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS=/opt/theoremos-mathlib/.lake/packages \
    DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED=/opt/theoremos-proof-environment-seed/manifest.json \
    DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SOURCE_SEED=/opt/theoremos-proof-source-seed/manifest.json \
    THEOREMOS_CODEX_BACKEND_EXECUTABLE=/opt/theoremos-codex-backend/codex \
    DEEPSCIENTIST_MATH_CODEX_EXECUTABLE=/opt/theoremos-codex-backend/codex \
    THEOREMOS_WORKER_NATIVE_ONLY=1
RUN ln -s /opt/theorem-os/theorem-os /usr/local/bin/theorem-os \
    && theorem-os build --native-only --root /opt/theorem-os --state-root /opt/runtime-state > /opt/theoremos-native-build.json \
    && chmod -R a+rX /opt/runtime-state
USER 10001:10001
RUN --mount=type=bind,source=scripts/codex-backend/check-capabilities.py,target=/check-capabilities.py \
    timeout 30s python3 /check-capabilities.py "$THEOREMOS_CODEX_BACKEND_EXECUTABLE"
ARG THEOREMOS_SOURCE_COMMIT=unknown
LABEL org.opencontainers.image.revision=$THEOREMOS_SOURCE_COMMIT \
      org.theoremos.native-agent-control=v1 \
      org.theoremos.native-team-workflow=v1 \
      org.theoremos.team-profile-preferences=v1 \
      org.theoremos.team-expert-cards=v1 \
      org.theoremos.rust-proof-inputs=v5 \
      org.theoremos.worker-control=v1
ENV THEOREMOS_SOURCE_COMMIT=$THEOREMOS_SOURCE_COMMIT
ENTRYPOINT ["/opt/theorem-os/apps/web/worker-entrypoint.sh"]

FROM native-source AS native-web-static
RUN --mount=type=cache,id=theoremos-crates-registry,target=/usr/local/cargo/registry,sharing=locked \
    cargo build --locked --release -p theoremos-web

FROM native-web-static AS web-dependencies
WORKDIR /opt/theorem-os
COPY package.json bun.lock ./
RUN /build/target/release/theoremos-web-assets dependencies .

FROM native-source AS native-browser
COPY scripts/install-wasm-bindgen.sh /build/install-wasm-bindgen.sh
COPY docs/assets/replay.json docs/assets/replay.json
COPY docs/web/archive-workflow-notes.json docs/web/archive-workflow-notes.json
COPY apps/web/i18n/*.json apps/web/i18n/
COPY apps/web/formalizationStopReasons.json apps/web/problemExamples.json apps/web/
RUN rustup target add wasm32-unknown-unknown \
    && sh /build/install-wasm-bindgen.sh /usr/local/bin
RUN --mount=type=cache,id=theoremos-crates-registry,target=/usr/local/cargo/registry,sharing=locked \
    cargo build --locked --release -p theoremos-browser --target wasm32-unknown-unknown \
    && wasm-bindgen --target web --no-typescript --out-name workbench --out-dir /build/browser \
       target/wasm32-unknown-unknown/release/theoremos_browser.wasm \
    && cargo build --locked --release -p theoremos-browser --target wasm32-unknown-unknown \
       --no-default-features --features formalization-report \
    && wasm-bindgen --target web --no-typescript --out-name formalization-report --out-dir /build/browser \
       target/wasm32-unknown-unknown/release/theoremos_browser.wasm \
    && cargo build --locked --release -p theoremos-browser --target wasm32-unknown-unknown \
       --no-default-features --features proof-figures \
    && wasm-bindgen --target web --no-typescript --out-name proof-figures --out-dir /build/browser \
       target/wasm32-unknown-unknown/release/theoremos_browser.wasm

FROM debian:bookworm-slim AS web-assets
WORKDIR /opt/theorem-os
COPY --from=web-dependencies /opt/theorem-os/node_modules ./node_modules
COPY --from=native-web-static /build/target/release/theoremos-web-assets /usr/local/libexec/theoremos-web-assets
COPY --from=native-browser /build/browser /opt/theoremos-browser
ENV THEOREMOS_BROWSER_ASSETS=/opt/theoremos-browser \
    THEOREMOS_REPORT_BROWSER_ASSETS=/opt/theoremos-browser \
    THEOREMOS_FIGURE_BROWSER_ASSETS=/opt/theoremos-browser
COPY package.json tsconfig.json LICENSE ./
COPY apps/web ./apps/web
COPY rust/web/community-limits.json rust/web/trajectory.json ./rust/web/
COPY src ./src
COPY resources ./resources
COPY docs/assets ./docs/assets
COPY docs/web ./docs/web
COPY docs/archive.html docs/site.css docs/process.css docs/replay.css ./docs/
COPY docs/en/archive.html ./docs/en/archive.html
COPY research/openai-math ./research/openai-math
ARG THEOREMOS_SOURCE_COMMIT=unknown
RUN /usr/local/libexec/theoremos-web-assets .

FROM source AS web-compatibility
COPY --from=web-assets /opt/theorem-os/out ./out
COPY --from=native-web-static /build/target/release/libtheoremos_web.so /usr/local/libexec/theoremos-web.node
COPY --from=native-web-static /build/target/release/theoremos-web /usr/local/bin/theoremos-web
COPY --from=native-web-static /build/target/release/theoremos-web-docker /usr/local/libexec/theoremos-web-docker
COPY --from=docker-cli /usr/local/bin/docker /usr/local/bin/docker
ENV THEOREMOS_WEB_DOCKER_HOST=/usr/local/libexec/theoremos-web-docker \
    THEOREMOS_WEB_STATIC_ADDON=/usr/local/libexec/theoremos-web.node
ARG THEOREMOS_SOURCE_COMMIT=unknown
LABEL org.opencontainers.image.revision=$THEOREMOS_SOURCE_COMMIT
ENV THEOREMOS_WEB_HOST=0.0.0.0 THEOREMOS_WEB_PORT=8787 THEOREMOS_SOURCE_COMMIT=$THEOREMOS_SOURCE_COMMIT
EXPOSE 8787
CMD ["theoremos-web", "--compatibility"]

FROM debian:bookworm-slim AS web-native
RUN apt-get -o Acquire::Retries=3 update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /opt/theorem-os
COPY --from=native-web-static /build/target/release/theoremos-web /usr/local/bin/theoremos-web
COPY --from=native-web-static /build/target/release/theoremos-web-docker /usr/local/libexec/theoremos-web-docker
COPY --from=docker-cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=web-assets /opt/theorem-os/out/web ./out/web
COPY resources/theorem-os-library/release ./resources/theorem-os-library/release
COPY skills/theoremos-research/references/domain-experts.md skills/theoremos-research/references/team-roles.md ./skills/theoremos-research/references/
COPY apps/web/sample/run.json ./apps/web/sample/run.json
COPY LICENSE NOTICE ./
ARG THEOREMOS_SOURCE_COMMIT=unknown
LABEL org.opencontainers.image.revision=$THEOREMOS_SOURCE_COMMIT
ENV THEOREMOS_WEB_DOCKER_HOST=/usr/local/libexec/theoremos-web-docker \
    THEOREMOS_WEB_HOST=0.0.0.0 \
    THEOREMOS_WEB_PORT=8787 \
    THEOREMOS_SOURCE_COMMIT=$THEOREMOS_SOURCE_COMMIT
EXPOSE 8787
CMD ["theoremos-web"]

FROM worker-native AS worker

FROM web-native AS web
