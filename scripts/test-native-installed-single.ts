import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

const exec = promisify(execFile);
const configured = process.env.THEOREMOS_TEST_CLI;
assert(configured, 'Set THEOREMOS_TEST_CLI to the installed theorem-os binary');
const binary = fs.realpathSync(configured);
const cwd = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-installed-single-')));
const profile = path.join(cwd, 'profile');
const proof = path.join(cwd, 'proof.lean');
const output = path.join(cwd, 'result.json');
const continuation = path.join(cwd, 'continued.json');
const peer = path.join(cwd, 'peer');
const turns = path.join(cwd, 'turns');
const home = path.join(cwd, 'home');
const env = {
  PATH: '/usr/bin:/bin',
  HOME: home,
  ELAN_HOME: process.env.ELAN_HOME || path.join(os.homedir(), '.elan'),
  CODEX_HOME: profile,
  XDG_STATE_HOME: path.join(cwd, 'state'),
  DEEPSCIENTIST_MATH_ENV_FILE: path.join(cwd, 'no.env'),
  TMPDIR: cwd,
  FIXTURE_REPLAY_PROOF: proof,
  FIXTURE_TURNS: turns,
};
const invoke = (...args: string[]) => exec(binary, args, { cwd, env, timeout: 90_000 });
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
const provider = http.createServer((request, response) => {
  response.writeHead(request.method === 'HEAD' && request.url === '/v1/models' ? 200 : 404).end();
});

try {
  await new Promise<void>(resolve => provider.listen(0, '127.0.0.1', resolve));
  const address = provider.address();
  assert(address && typeof address !== 'string');
  fs.mkdirSync(home);
  fs.mkdirSync(profile);
  fs.copyFileSync(new URL('../tests/fixtures/native-independent-peer.py', import.meta.url), peer);
  fs.chmodSync(peer, 0o700);
  fs.writeFileSync(
    path.join(profile, 'config.toml'),
    'model_provider = "offline_fixture"\n[model_providers.offline_fixture]\n' +
      `base_url = "http://127.0.0.1:${address.port}/v1"\n`,
  );
  const source = path.join(cwd, 'draft.lean');
  const pack = path.join(cwd, 'pack.json');
  const task = path.join(cwd, 'task.md');
  const work = path.join(cwd, 'work');
  const declaration =
    'import Submission.Library.Fixture.Bump\n' + 'theorem packed (n : Nat) : Fixture.bump n = n + 1 := by ';
  fs.writeFileSync(source, declaration + 'sorry\n');
  fs.writeFileSync(proof, declaration + 'exact Fixture.bump_spec n\n');
  fs.writeFileSync(task, 'Prove the property of the frozen bump definition.\n');
  fs.writeFileSync(
    pack,
    JSON.stringify({
      schema: 'theorem-os.library-pack.v1',
      modules: [
        {
          file: 'Submission/Library/Fixture/Bump.lean',
          source:
            'namespace Fixture\ndef bump (n : Nat) : Nat := n + 1\n' +
            'theorem bump_spec (n : Nat) : bump n = n + 1 := by rfl\nend Fixture\n',
          origin: { kind: 'upstream', repository: 'fixture', commit: 'a'.repeat(40), file: 'Fixture/Bump.lean' },
        },
      ],
    }),
  );
  const bootstrapped = await invoke(
    'bootstrap-lean-task',
    '--environment',
    'standard',
    '--source',
    source,
    '--workspace',
    work,
    '--task-file',
    task,
    '--library-pack',
    pack,
  );
  const original = JSON.parse(bootstrapped.stdout);
  const { buildManifestRef } = JSON.parse((await invoke('build', '--native-only')).stdout);
  const manifest = read(buildManifestRef);
  assert.equal(manifest.schema, 'theorem-os.native-build-manifest.v1');
  assert.equal(manifest.sourceRoot, path.dirname(binary));

  const args = [
    'run',
    '--workers',
    '1',
    '--workspace',
    work,
    '--task-file',
    task,
    '--output',
    output,
    '--build-manifest',
    buildManifestRef,
    '--codex',
    peer,
    '--check-statement',
    '--max-turns',
    '1',
    '--max-run-seconds',
    '70',
    '--max-turn-seconds',
    '50',
  ];
  await invoke(...args, '--startup-only');
  const prepared = read(output);
  assert.equal(prepared.status, 'prepared');
  const preparedState = read(prepared.stateFile);
  assert.equal(preparedState.turns, 0);
  assert.equal(preparedState.compactSoloResearch, true);
  assert.equal(fs.existsSync(turns), false);
  await exec(binary, [...args, '--resume'], {
    cwd,
    env: { ...env, FIXTURE_COMPACT_SOLO: '1' },
    timeout: 90_000,
  });
  const result = read(output);
  assert.equal(result.status, 'evaluated_passed');
  assert.equal(result.evaluator.method, 'host-lean-kernel-all-targets');
  const state = read(result.stateFile);
  const checked = result.evaluator.verification;
  assert.equal(checked.commit, state.check.commit);
  assert.notEqual(checked.verification.sessionId, state.check.verification.sessionId);
  assert.equal(checked.verification.results[0].theoremName, 'packed');
  for (const name of ['statement-diagnostics.json', 'library-pack-diagnostics.json']) {
    const report = read(path.join(path.dirname(result.stateFile), name));
    assert.equal(report.commit, original.baseCommit);
    assert.equal(report.exitCode, 0);
  }
  const saved = fs.readFileSync(result.stateFile);
  await invoke(...args, '--resume');
  assert.deepEqual(read(output), result);
  assert.deepEqual(fs.readFileSync(result.stateFile), saved);
  assert.equal(fs.readFileSync(turns, 'utf8').trim().split('\n').length, 1);

  // Reopen the original problem in the disposable workspace after the first
  // run published its accepted commit there. Its archived worktree stays fixed.
  await exec('git', ['reset', '--hard', original.baseCommit], { cwd: work, env });
  const continuationArgs = args.map(value => (value === output ? continuation : value));
  const fileSkill = ['--research-mode', 'skill', '--skill-loading', 'file'];
  await invoke(...continuationArgs, '--startup-only', ...fileSkill);
  await invoke(...continuationArgs, '--startup-only', '--resume');
  const newPrepared = read(continuation);
  const fileSkillIdentity = read(newPrepared.stateFile).researchSkill;
  assert.equal(fileSkillIdentity.loading, 'file');
  assert.equal(read(newPrepared.stateFile).agentSessionPlan.skillLoading, 'file');
  const newRuntime = path.dirname(newPrepared.stateFile);
  const newTree = path.join(newRuntime, 'worktree');
  const sourceDraft = path.join(path.dirname(result.stateFile), 'worktree', 'RESEARCH.md');
  fs.writeFileSync(sourceDraft, 'Fixture carryover research note.\n');
  const seedArgs = [
    'continuation-seed',
    '--source-run',
    output,
    '--run',
    continuation,
    '--build-manifest',
    buildManifestRef,
  ];
  const seed = await invoke(...seedArgs);
  const [installed, complete] = seed.stdout
    .trim()
    .split('\n')
    .map(line => JSON.parse(line));
  assert.equal(installed.acceptance, 'not-assessed');
  assert.equal(complete.stage, 'complete');
  assert.equal(fs.statSync(path.join(newRuntime, 'continuation-seed.json')).mode & 0o777, 0o400);
  assert.deepEqual(JSON.parse((await invoke(...seedArgs)).stdout), complete);
  assert.deepEqual(fs.readFileSync(result.stateFile), saved);
  assert.equal(fs.readFileSync(sourceDraft, 'utf8'), 'Fixture carryover research note.\n');
  assert.equal(read(newPrepared.stateFile).continuationDigest, complete.snapshotDigest);
  const continuedProject = path.join(newTree, read(newPrepared.stateFile).problem.projectRelative);
  assert.deepEqual(fs.readFileSync(path.join(continuedProject, 'Submission.lean')), fs.readFileSync(proof));
  assert.equal(fs.readFileSync(turns, 'utf8').trim().split('\n').length, 1);

  const continuationReport = path.join(newRuntime, 'continuation-seed.json');
  fs.chmodSync(continuationReport, 0o600);
  await assert.rejects(invoke(...continuationArgs, '--resume'), /math_continuation_seed_source_not_frozen/);
  fs.chmodSync(continuationReport, 0o400);
  const fixtureResume = () =>
    exec(binary, [...continuationArgs, '--resume'], {
      cwd,
      env: { ...env, FIXTURE_CONTINUATION_QUERY: 'carryover', FIXTURE_REPLAY_PROOF: '', FIXTURE_SKILL_LOADING: 'file' },
      timeout: 90_000,
    });
  await fixtureResume();
  const continued = read(continuation);
  assert.equal(continued.status, 'evaluated_passed');
  assert.notEqual(continued.evaluator.verification.verification.sessionId, checked.verification.sessionId);
  assert.equal(continued.evaluator.verification.verification.results[0].theoremName, 'packed');
  await fixtureResume();
  assert.deepEqual(read(continuation), continued);
  assert.deepEqual(read(continued.stateFile).researchSkill, fileSkillIdentity);
  assert.equal(fs.readFileSync(turns, 'utf8').trim().split('\n').length, 2);

  await exec('git', ['reset', '--hard', original.baseCommit], { cwd: work, env });
  const attachedOutput = path.join(cwd, 'attached.json');
  const attachedArgs = args.map(value => (value === output ? attachedOutput : value));
  const attachmentFile = path.join(cwd, 'old-notes.md');
  const inputFile = path.join(cwd, 'continuation-input.json');
  const hash = (text: string | Buffer) => createHash('sha256').update(text).digest('hex');
  const writeAttachment = (text: string) => {
    fs.writeFileSync(attachmentFile, text);
    fs.writeFileSync(
      inputFile,
      JSON.stringify({
        schema: 'theorem-os.continuation-input.v1',
        taskDigest: state.taskDigest,
        problemReceiptDigest: state.problem.receiptDigest,
        attachments: [
          {
            id: 'old-notes',
            kind: 'research-notes',
            path: path.basename(attachmentFile),
            bytes: Buffer.byteLength(text),
            sha256: hash(text),
          },
        ],
      }),
    );
  };
  const notes = 'Fixture carryover research note from an explicit attachment.\n';
  writeAttachment(notes);
  const manifestArgs = ['--continuation-manifest', inputFile];
  await invoke(...attachedArgs, '--startup-only', '--research-mode', 'skill', ...manifestArgs);
  const attachedState = read(read(attachedOutput).stateFile);
  assert.equal(attachedState.researchMode, 'skill');
  assert.equal(attachedState.agentSessionPlan.skillLoading, 'native');
  assert.deepEqual(attachedState.researchSkill, { ...fileSkillIdentity, loading: 'native' });
  assert.match(attachedState.researchSkill.digest, /^[a-f0-9]{64}$/);
  const attachedRuntime = path.dirname(attachedState.worktree);
  assert.equal(
    hash(fs.readFileSync(path.join(attachedRuntime, 'continuation.json'))),
    attachedState.continuationDigest,
  );
  assert.equal(
    (await exec('git', ['rev-parse', 'HEAD'], { cwd: attachedState.worktree, env })).stdout.trim(),
    original.baseCommit,
  );
  writeAttachment('A different attachment.\n');
  await assert.rejects(invoke(...attachedArgs, '--resume', ...manifestArgs), /math_resume_continuation_changed/);
  await assert.rejects(invoke(...attachedArgs, '--resume', '--skill-loading', 'file'), /math_resume_identity_changed/);
  fs.unlinkSync(attachmentFile);
  fs.unlinkSync(inputFile);
  await exec(binary, [...attachedArgs, '--resume'], {
    cwd,
    env: { ...env, FIXTURE_CONTINUATION_QUERY: 'carryover', FIXTURE_SKILL_LOADING: 'native' },
    timeout: 90_000,
  });
  const attached = read(attachedOutput);
  assert.equal(attached.status, 'evaluated_passed');
  assert.equal(read(attached.stateFile).continuationDigest, attachedState.continuationDigest);
  assert.deepEqual(read(attached.stateFile).researchSkill, attachedState.researchSkill);
  assert.equal(fs.readFileSync(turns, 'utf8').trim().split('\n').length, 3);
  console.log(
    'Installed Rust CLI independently accepted proofs in Lean with a frozen library pack, native and file Skill loading, and frozen continuation material.',
  );
} catch (error) {
  if (fs.existsSync(output)) console.error(JSON.stringify(read(output)));
  if (fs.existsSync(continuation)) console.error(JSON.stringify(read(continuation)));
  throw error;
} finally {
  provider.close();
  fs.rmSync(cwd, { recursive: true, force: true });
}
