// Exercise the published CLI and the worker binary in the same disposable, unsealed project.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const repo = fileURLToPath(new URL('..', import.meta.url));
const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-check-lean-')));
const commands = [
  [process.execPath, path.join(repo, 'scripts/mathematics/checkLean.ts')],
  ...(process.argv.includes('--worker-only') ? [] : [[path.join(repo, 'target/release/theorem-os'), 'check-lean']]),
  [path.join(repo, 'target/release/theorem-os-agent'), 'check-lean'],
];
const pin = 'leanprover/lean4:v4.36.0';
const elan = process.env.ELAN_HOME || path.join(os.homedir(), '.elan');
const bin = path.join(elan, 'toolchains', pin.replace('/', '--').replace(':', '---'), 'bin');

try {
  fs.writeFileSync(path.join(root, 'lean-toolchain'), pin + '\n');
  fs.writeFileSync(path.join(root, 'lakefile.toml'), 'name = "fixture"\n[[lean_lib]]\nname = "Submission"\n');
  fs.writeFileSync(
    path.join(root, 'lake-manifest.json'),
    JSON.stringify({
      version: '1.2.0',
      name: 'fixture',
      packagesDir: '.lake/packages',
      lakeDir: '.lake',
      packages: [],
    }),
  );
  fs.writeFileSync(path.join(root, 'Submission.lean'), 'theorem checked : True := by trivial\n');
  const env = {
    ...process.env,
    PATH: bin + ':/usr/bin:/bin',
    ELAN_HOME: elan,
    DEEPSCIENTIST_MATH_ENV_FILE: path.join(root, 'no.env'),
  };
  const args = ['--workspace', root, '--file', 'Submission.lean'];
  function run(command: string[], flags: string[], backend: string) {
    const child = spawnSync(command[0]!, [...command.slice(1), ...args, ...flags], {
      cwd: root,
      env: { ...env, DEEPSCIENTIST_MATH_SANDBOX_BACKEND: backend },
      timeout: 30_000,
      encoding: 'utf8',
    });
    assert.ifError(child.error);
    assert.ok(child.stdout, child.stderr);
    return { status: child.status, body: JSON.parse(child.stdout) };
  }
  for (const backend of ['bwrap', 'unshare']) {
    let reference;
    for (const command of commands) {
      // Every entry must compile at least once for this backend.
      fs.rmSync(path.join(root, '.lake'), { recursive: true, force: true });
      const { status, body } = run(command, [], backend);
      assert.equal(status, 0, JSON.stringify(body));
      const query = run(command, ['--type', 'True', '--context', 'checked', '--expression', 'True.intro'], backend);
      assert.equal(query.status, 0, JSON.stringify(query.body));
      assert.deepEqual(query.body.constants, ['True.intro']);
      const hit = run(command, [], backend);
      assert.equal(hit.body.phases[0].cached, true);
      const actual = {
        source: body.sourceDigest,
        environment: body.environmentDigest,
        files: query.body.sourceFiles,
        projection: query.body.projectionDigest,
        type: query.body.type,
        constants: query.body.constants,
        first: body.diagnosticArtifacts,
        evidence: query.body.evidence,
      };
      if (reference) assert.deepEqual(actual, reference);
      else reference = actual;
    }
  }
  // Capture the isolated container invocation on hosts without a container daemon.
  const tools = path.join(root, 'tools');
  fs.mkdirSync(tools);
  const log = path.join(root, 'container-argv');
  const code = ['#!/bin/sh', 'if [ "$1" = "--version" ]; then echo "Lean (version 4.36.0, test)"; fi'];
  for (const name of ['lean', 'lake'])
    fs.writeFileSync(path.join(tools, name), code.join('\n') + '\n', { mode: 0o755 });
  for (const kind of ['docker', 'podman']) {
    fs.writeFileSync(
      path.join(tools, kind),
      '#!/bin/sh\nprintf "%s\\n" "$@" >' + "'" + log.replaceAll("'", "'\\''") + "'\nexit 1\n",
      { mode: 0o755 },
    );
    let previous;
    for (const command of commands) {
      fs.rmSync(path.join(root, '.lake'), { recursive: true, force: true });
      const child = spawnSync(command[0]!, [...command.slice(1), ...args], {
        encoding: 'utf8',
        timeout: 10_000,
        env: {
          ...env,
          PATH: tools,
          ELAN_HOME: '',
          DEEPSCIENTIST_MATH_SANDBOX_BACKEND: kind,
          DEEPSCIENTIST_MATH_SANDBOX_IMAGE: 'fixture@sha256:' + 'e'.repeat(64),
        },
      });
      const body = JSON.parse(child.stdout);
      assert.equal(body.sandboxBackend, kind, JSON.stringify(body));
      const actual = fs.readFileSync(log, 'utf8');
      assert.ok(actual.includes('--network=none'));
      if (previous) assert.equal(actual, previous);
      else previous = actual;
    }
  }
  console.log(
    'Lean file and type checks matched on the namespace backends. Docker and Podman invocation arguments matched the original CLI.',
  );
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
