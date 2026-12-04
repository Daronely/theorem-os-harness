import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { canonicalMathJson, mathDigest, withMathRuntimeLease } from '../src/math/mathRuntimeIo';
import { readSolverRunState } from '../src/solver/archive';
import { drainPlanApprovals, planApprovalStatus } from '../src/solver/planApproval';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const native = process.env.THEOREMOS_TEST_CLI || path.join(root, 'target/release/theorem-os');
const temp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-human-approval-')));
const output = path.join(temp, 'result.json');
const directory = output + '.runtime';
fs.mkdirSync(directory);
const file = path.join(directory, 'state.json');
const log = path.join(directory, 'plan-approvals.jsonl');
const version = mathDigest('isolated plan');
const plan = { id: 'g', kind: 'goal', objective: 'fixture', dependsOn: [], revision: 1 };
const cooperation = { tasks: [{ task: plan, status: 'pending', attempts: 0 }], planVersion: version };
const team = {
  schema: 'theorem-os.agent-team.v1',
  transport: 'native-agent-control',
  workers: [],
  events: [],
  deliveries: [],
  adoptions: [],
  operations: [],
};
const state = {
  schema: 'deepscientist.math.solver.v1',
  runId: 'fixture',
  phase: 'running',
  turns: 1,
  worktree: directory,
  problem: { workspace: directory, receiptDigest: 'p' },
  taskDigest: 't',
  buildDigest: 'b',
  environmentDigest: 'e',
  evaluatorDigest: 'a',
  model: 'fixture',
  effort: 'none',
  planApproval: true,
  cooperation,
  agentTeam: team,
};
const args = ['--run', output, '--approve-plan', version];
const run = (nativeMode: boolean) =>
  nativeMode
    ? spawnSync(native, ['edit', ...args], { encoding: 'utf8', env: { ...process.env, PATH: '' } })
    : spawnSync(process.execPath, [path.join(root, 'scripts/mathematics/editMathRun.ts'), ...args], {
        encoding: 'utf8',
      });
let checks = 0;
function fail(reason: string) {
  const before = fs.existsSync(log) ? fs.readFileSync(log) : null;
  for (const n of [false, true]) {
    const p = run(n);
    assert.equal(p.status, 1, p.stdout);
    assert.equal(p.stderr.trim(), reason);
    assert.deepEqual(fs.existsSync(log) ? fs.readFileSync(log) : null, before);
  }
  checks++;
}
const write = (delta: Record<string, unknown> = {}) => fs.writeFileSync(file, JSON.stringify({ ...state, ...delta }));
try {
  write();
  fs.writeFileSync(
    output,
    JSON.stringify({ schema: 'deepscientist.math.run.v2', runId: state.runId, stateFile: file }),
  );
  const good = run(true);
  assert.equal(good.status, 0, good.stderr);
  const receipt = JSON.parse(good.stdout);
  assert.equal(receipt.status, 'queued');
  assert.equal(receipt.planVersion, version);
  assert.equal(fs.statSync(log).mode & 0o777, 0o600);
  // The existing solver must accept the native entry only when it drains its own queue.
  const observed = readSolverRunState(file);
  assert.equal(planApprovalStatus(observed), 'pending');
  drainPlanApprovals(
    observed,
    file,
    new AbortController().signal,
    () => {},
    () => {},
  );
  assert.equal(planApprovalStatus(observed), 'approved');
  assert.equal(observed.cooperation!.planApproval!.approvedId, receipt.id);
  assert.equal(observed.cooperation!.planApproval!.approvedVersion, version);
  checks++;
  fs.unlinkSync(log);
  for (const [patch, reason] of [
    [{ phase: 'finished' }, 'math_plan_approval_run_inactive'],
    [{ planApproval: false }, 'math_plan_approval_not_required'],
    [{ cooperation: { ...cooperation, tasks: [] } }, 'math_plan_approval_plan_unavailable'],
    [{ cooperation: { ...cooperation, planVersion: 'other' } }, 'math_plan_approval_version_conflict'],
    [{ cooperation: { ...cooperation, planApproval: { approvedAt: 1 } } }, 'math_plan_approval_already_approved'],
    [
      { workerCount: 2 },
      'math_legacy_collaboration_retired: resume with the historical TheoremOS revision that created this run.',
    ],
    [
      { cooperation: { ...cooperation, tasks: [{ task: plan, status: 'impossible', attempts: 0 }] } },
      'math_resume_state_invalid:cooperation.tasks.0.status',
    ],
    [
      { usageAccounting: { startedTurns: 1, reportedTurns: 3, pending: false, incomplete: false } },
      'math_resume_state_invalid:usageAccounting',
    ],
  ] as const) {
    write(patch);
    fail(reason);
  }
  // Frozen expert cards require their canonical digest; this is an unrelated optional field
  // and must still invalidate the entire state before an editor can queue anything.
  const card = {
    assetId: 'local',
    version: 'v1',
    digest: 'e'.repeat(64),
    name: ' Alice ',
    summary: 's',
    knowledge: 'sample',
  };
  const cards = [card];
  const goodDigest = mathDigest(canonicalMathJson([{ ...card, name: 'Alice' }]));
  const personal = (digest: string) => ({ mode: 'team', maxAgents: 2, personalExperts: { cards, digest } });
  write({ researchDelegation: personal(goodDigest) });
  assert.equal(run(true).status, 0);
  write({ researchDelegation: personal('a'.repeat(64)) });
  fail('math_resume_state_invalid:researchDelegation.personalExperts');
  write();
  fs.writeFileSync(log, '{"id":"incomplete"}');
  fail('math_plan_approval_incomplete_log');
  fs.writeFileSync(
    log,
    'not-json\n' +
      Array.from({ length: 64 }, (_, i) => JSON.stringify({ id: String(i), planVersion: version }) + '\n').join(''),
  );
  fail('math_plan_approval_limit');
  fs.writeFileSync(log, '');
  fs.linkSync(log, log + '.link');
  fail('math_runtime_integrity');
  fs.unlinkSync(log + '.link');
  await withMathRuntimeLease(
    { lockPath: path.join(directory, 'plan-approvals.lock'), flockExecutable: '/usr/bin/flock' },
    async () => {
      fail('math_runtime_lease_busy');
    },
  );
  fs.writeFileSync(
    output,
    JSON.stringify({ schema: 'deepscientist.math.run.v2', runId: 'different', stateFile: file }),
  );
  fail('math_inspect_result_identity_mismatch');
  console.log(`Native edit passed ${checks} authorization, state-integrity, and journal checks in a disposable run.`);
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
