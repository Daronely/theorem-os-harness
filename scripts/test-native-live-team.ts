import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const root = path.resolve(import.meta.dirname, '..');
const binary = path.resolve(process.env.THEOREMOS_TEST_CLI ?? path.join(root, 'target/release/theorem-os'));
const [backend, outputDirectory] = process.argv.slice(2);
assert(backend && outputDirectory, 'Usage: bun scripts/test-native-live-team.ts PATCHED_CODEX NEW_OUTPUT_DIRECTORY');
const codex = fs.realpathSync(backend);
fs.accessSync(codex, fs.constants.X_OK);
fs.accessSync(path.join(path.dirname(codex), 'codex-code-mode-host'), fs.constants.X_OK);
const directory = path.resolve(outputDirectory);
fs.mkdirSync(directory, { mode: 0o700 });
const workspace = path.join(directory, 'work');
const output = path.join(directory, 'result.json');
const stateFile = path.join(output + '.runtime', 'state.json');
const controlFile = path.join(output + '.runtime', 'agent-team/control.json');
const readyFile = '.scratch/live-smoke-ready';
const source = path.join(directory, 'draft.lean');
const task = path.join(directory, 'task.md');
fs.writeFileSync(source, 'theorem liveTeamSmoke (p q : Prop) : p ∧ q → q ∧ p := by\n  sorry\n');
fs.writeFileSync(
  task,
  [
    'Prove the given theorem in Lean. This small fixture tests team recovery and host verification.',
    `Before any other work, spawn reviewer with fork_turns "none" and ask it to run just one command: touch ${readyFile} && sleep 30. Then wait for the test harness to restart this run.`,
    'After the restart, use followup_task on /root/reviewer. Ask the reviewer to send one short proof suggestion to /root with send_message and finish without shell commands.',
    'Wait for the suggestion before doing other work. Then use one shell command to read .scratch/worker-project.json and write the proof to the project’s Submission.lean. Leave all other files unchanged. End your turn immediately after writing the proof. The host will run Lean and check ownership.',
  ].join('\n') + '\n',
);
const env = { ...process.env, DEEPSCIENTIST_MATH_ENV_FILE: path.join(directory, 'empty.env') };
fs.writeFileSync(env.DEEPSCIENTIST_MATH_ENV_FILE, '');
const read = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));
function command(args: string[]) {
  const result = spawnSync(binary, args, { cwd: directory, env, encoding: 'utf8' });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, result.stderr);
  return JSON.parse(result.stdout);
}
command([
  'bootstrap-lean-task',
  '--environment',
  'standard',
  '--source',
  source,
  '--task-file',
  task,
  '--workspace',
  workspace,
]);
const manifest = command(['build', '--native-only', '--state-root', directory]).buildManifestRef;
const args = [
  'run',
  '--agent-team',
  '2',
  '--codex',
  codex,
  '--workspace',
  workspace,
  '--task-file',
  task,
  '--output',
  output,
  '--build-manifest',
  manifest,
  '--check-statement',
  '--effort',
  'low',
  '--max-turns',
  '6',
  '--max-total-tokens',
  // This fixture checks recovery even when interrupting a live request leaves
  // a usage receipt incomplete. The run still has hard turn and time limits.
  '0',
  '--max-run-seconds',
  '210',
  '--max-turn-seconds',
  '90',
];
function run(label: string, options: string[]) {
  const log = fs.openSync(path.join(directory, `${label}.log`), 'wx', 0o600);
  try {
    const child = spawn(binary, options, { cwd: directory, env, stdio: ['ignore', log, log] });
    const exited = new Promise<number | null>((resolve, reject) => {
      child.once('error', reject);
      child.once('exit', resolve);
    });
    return { child, exited };
  } finally {
    fs.closeSync(log);
  }
}
const first = run('initial', args);
let memberThread: string | undefined;
let leadThread: string | undefined;
try {
  const deadline = Date.now() + 100_000;
  while (first.child.exitCode === null && !first.child.signalCode && Date.now() < deadline) {
    if (fs.existsSync(controlFile) && fs.existsSync(stateFile)) {
      const { archive } = read(controlFile);
      const member = archive.workers?.[0];
      const lead = archive.nativeControl?.rootThreadId;
      const pending = read(stateFile).requestUsageAccounting?.pendingRequests ?? 0;
      if (
        lead &&
        member?.native?.submissionId &&
        pending === 0 &&
        fs.existsSync(path.join(member.worktree, readyFile))
      ) {
        memberThread = member.native.threadId;
        leadThread = lead;
        break;
      }
    }
    await delay(100);
  }
} finally {
  first.child.kill('SIGTERM');
  const exit = await first.exited;
  assert(memberThread && leadThread, `No live team checkpoint was observed. See ${directory}/initial.log`);
  assert.equal(exit, 4);
  assert.equal(read(output).status, 'limit_reached');
}
const resumed = await run('resumed', [...args, '--resume']).exited;
assert.equal(resumed, 0, `The resumed team did not finish. See ${directory}/resumed.log`);
const result = read(output);
const state = read(stateFile);
assert.equal(result.status, 'evaluated_passed');
assert.equal(state.threadId, leadThread);
assert.equal(state.agentTeam.workers[0].native.threadId, memberThread);
assert(
  state.agentTeam.nativeControl.mailbox.some(
    ({ author, recipient, sentAt }: Record<string, string>) => author !== '/root' && recipient === '/root' && sentAt,
  ),
);
assert.equal(result.evaluator.verification.commit, state.check.commit);
assert.notEqual(result.evaluator.verification.verification.sessionId, state.check.verification.sessionId);
assert.equal(result.explanations?.status, 'approved', JSON.stringify(result.explanations));
assert.equal(result.explanations.language, 'zh');
const [explanation] = result.explanations.targets;
assert.equal(result.explanations.targets.length, 1);
assert.equal(explanation.target, 'liveTeamSmoke');
assert.equal(explanation.status, 'approved');
assert(fs.readFileSync(explanation.proof, 'utf8').trim());
const evidence = {
  schema: 'theorem-os.native-live-team-test.v1',
  build: manifest,
  status: result.status,
  leadThread,
  memberThread,
  proofCommit: state.check.commit,
  checkpointSession: state.check.verification.sessionId,
  finalSession: result.evaluator.verification.verification.sessionId,
  reportedRequests: state.requestUsageAccounting?.reportedRequests,
  explanation: { status: explanation.status, language: result.explanations.language, proof: explanation.proof },
};
fs.writeFileSync(path.join(directory, 'evidence.json'), JSON.stringify(evidence, null, 2) + '\n', { mode: 0o600 });
console.log(JSON.stringify(evidence));
