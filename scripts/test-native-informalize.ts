import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { workflowHarnessFixture } from '../tests/helpers/workflowHarnessFixture';
import { bindResearchHarness } from '../src/runtime/researchHarness';
import { buildFixture } from '../tests/helpers/formalizationFixture';
import { informalizationFixture, LIB_SOURCE, PROOF_SOURCE } from '../tests/helpers/informalizationFixture';
import { readInformalizationRequest } from '../src/math/informalization';

const temp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-explanation-')));
const roots: string[] = [];
try {
  const { root, manifest } = buildFixture(temp);
  const f = informalizationFixture(roots),
    dir = path.join(temp, 'native-explanation');
  const bin = process.env.THEOREMOS_TEST_CLI ?? path.resolve('target/release/theorem-os');
  const invoke = (phase: string, args: string[] = [], directory = dir) =>
    spawnSync(
      bin,
      ['__package', path.join(root, 'bin/math.ts'), 'informalize', '--phase', phase, '--directory', directory, ...args],
      {
        env: { ...process.env, PATH: '' },
        encoding: 'utf8',
      },
    );
  const options = [
    '--proof-file',
    path.join(f.project, 'Proof.lean'),
    '--target',
    'double_add_zero',
    '--environment',
    'standard',
    '--build-manifest',
    manifest,
  ];
  const prepared = invoke('prepare', options);
  assert.equal(prepared.status, 0, prepared.stderr);
  const ready = JSON.parse(prepared.stdout);
  assert.equal(ready.modelInvoked, false);
  assert.deepEqual(
    readInformalizationRequest(dir).sources.map(s => s.text),
    [LIB_SOURCE, PROOF_SOURCE],
  );
  const inspected = invoke('inspect');
  assert.equal(inspected.status, 0, inspected.stderr);
  const saved = JSON.parse(inspected.stdout);
  assert.deepEqual(saved.request, ready.request);
  assert.equal(saved.requestDigest, ready.requestDigest);
  assert.deepEqual(saved.artifact, { status: 'missing', valid: false });
  for (const id of ['claude-code', 'opencode', 'cli'] as const) {
    const peer = workflowHarnessFixture(temp, id);
    const dir = path.join(temp, 'prepared-' + id);
    const chosen = invoke('prepare', [...options, ...peer.flags], dir);
    assert.equal(chosen.status, 0, chosen.stderr);
    const result = readInformalizationRequest(dir).request;
    const bound = bindResearchHarness(
      id,
      peer.binding.executable,
      peer.binding.profile,
      process.env,
      result.writer.model,
    );
    assert.deepEqual(result.writer.agentHarness, bound);
    assert.ok(
      result.auditors.every(a => JSON.stringify(a.agentHarness) === JSON.stringify(result.writer.agentHarness)),
    );
  }
  fs.chmodSync(path.join(dir, 'sources/Lib.lean'), 0o600);
  fs.appendFileSync(path.join(dir, 'sources/Lib.lean'), '-- changed');
  const changed = invoke('inspect');
  assert.notEqual(changed.status, 0);
  assert.match(changed.stderr, /informalization_source_changed: Lib.lean/);
  console.log(
    'Native explanation prepare and inspect read two frozen modules without Bun and reject a changed dependency.',
  );
} finally {
  for (const directory of [...roots, temp]) fs.rmSync(directory, { recursive: true, force: true });
}
