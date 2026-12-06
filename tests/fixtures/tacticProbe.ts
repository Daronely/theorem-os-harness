import fs from 'node:fs';
import path from 'node:path';
import { mathDigest } from '../../src/math/mathRuntimeIo';
import { PANTOGRAPH_MANIFEST_ENV, PANTOGRAPH_SOURCE_COMMIT } from '../../src/math/pantographSession';

// Disposable Node child speaking Pantograph's newline-delimited protocol.
const program = String.raw`
import fs from 'node:fs';
import readline from 'node:readline';

const rootId = 7;
let nextId = rootId + 1;
const initialGoal = { name: 'main', target: { pp: '(n : Nat) → n + 0 = n' }, vars: [] };
const partialGoal = { name: 'main', target: { pp: 'n + 0 = n' }, vars: [{ userName: 'n', type: { pp: 'Nat' } }] };
const states = new Map([[rootId, { goals: [initialGoal], rootHasMVar: true }]]);
const reply = value => process.stdout.write(JSON.stringify(value) + '\n');
const error = desc => reply({ error: 'invalid', desc });

fs.writeFileSync(process.env.FIXTURE_PID, String(process.pid));
process.stdout.write('ready.\n');
readline.createInterface({ input: process.stdin }).on('line', line => {
  const { cmd, payload } = JSON.parse(line);
  fs.appendFileSync(process.env.FIXTURE_REQUESTS, line + '\n');
  if (cmd === 'options.set') return reply({});
  if (cmd === 'frontend.process') {
    const messages = process.env.FIXTURE_MODE === 'prefix-error'
      ? [{ severity: 'error', data: 'fixture prefix failed' }]
      : [];
    return reply({ units: [{ messages }] });
  }
  if (cmd === 'goal.start') return reply({ stateId: rootId, root: '?m.1' });
  const state = states.get(payload.stateId);
  if (!state) return error('fixture unknown state');
  if (cmd === 'goal.print') {
    return reply({ root: 'fixture proof', rootHasSorry: false, rootHasUnsafe: false, rootHasMVar: false, ...state });
  }
  if (cmd !== 'goal.tactic' || payload.goalId !== 0) return error('fixture unexpected command');

  const tactic = payload.tactic;
  if (tactic === 'hang') return;
  if (tactic === 'fail') return error('fixture tactic failed');
  if (tactic === 'parse-fail') return reply({ parseError: 'fixture parse failed' });
  if (!state.goals.length) return error('fixture no goals');
  const introduced = tactic === 'intro n';
  if (introduced && payload.stateId !== rootId) return error('fixture intro from stale root');
  const closes = ['rfl', 'exact?', 'taintProofA', 'taintProofB', 'close-mvar', 'close-carrier'].includes(tactic);
  const goal = tactic === 'flood' ? { name: 'flood', target: 'λ'.repeat(75000), vars: [] } : partialGoal;
  const goals = closes ? [] : [goal];
  const stateId = nextId++;
  states.set(stateId, {
    goals,
    rootHasSorry: tactic === 'taintProofA',
    rootHasUnsafe: tactic === 'taintProofB',
    rootHasMVar: !closes || tactic === 'close-mvar',
    ...(tactic === 'close-carrier' ? { root: { pp: 'fixture proof', sexp: '(const _theoremosTacticProbeTarget)' } } : {}),
  });
  const messages = tactic === 'exact?'
    ? [{ severity: 'information', data: 'Try this: exact Nat.add_zero n' }]
    : tactic === 'flood' ? [{ severity: 'information', data: 'λ'.repeat(75000) }] : [];
  return reply({ nextStateId: stateId, goals, messages, hasSorry: false, hasUnsafe: false });
});
`;

export function makeTacticProbeFixture(directory: string) {
  const project = path.join(directory, 'project');
  const packages = path.join(directory, 'packages');
  const manifest = path.join(directory, 'pantograph.json');
  const pidFile = path.join(directory, 'child.pid');
  const requestFile = path.join(directory, 'requests.jsonl');
  const envFile = path.join(directory, 'math.env');
  const executable = 'pantograph-fixture.mjs';
  fs.mkdirSync(project);
  fs.mkdirSync(packages);
  fs.writeFileSync(envFile, '');
  fs.writeFileSync(
    path.join(project, 'Probe.lean'),
    'import Mathlib\nopen Nat\nnamespace Fixture\n' +
      'def keepDefinition (n : Nat) := n + 0\n' +
      'theorem prior : True := by\n  brokenPriorProof\n' +
      'theorem target (n : Nat) : keepDefinition n = n := by\n  brokenTargetProof\n' +
      'badLaterCommand\nend Fixture\n',
  );
  const source = `#!${process.execPath}\n${program}`;
  fs.writeFileSync(path.join(directory, executable), source, { mode: 0o700 });
  fs.writeFileSync(
    manifest,
    JSON.stringify({
      schema: 'theorem-os.pantograph-backend.v1',
      sourceCommit: PANTOGRAPH_SOURCE_COMMIT,
      toolchain: 'leanprover/lean4:v4.33.1',
      executable,
      libraryDirectories: [],
      files: [{ path: executable, sha256: mathDigest(source) }],
    }),
  );
  const env: NodeJS.ProcessEnv = {
    PATH: process.env.PATH,
    DEEPSCIENTIST_MATH_ENV_FILE: envFile,
    DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX: 'fixture',
    [PANTOGRAPH_MANIFEST_ENV]: manifest,
    FIXTURE_PACKAGES: packages,
    FIXTURE_PID: pidFile,
    FIXTURE_REQUESTS: requestFile,
  };
  const requests = (): { cmd: string; payload: Record<string, unknown> }[] =>
    fs.existsSync(requestFile)
      ? fs.readFileSync(requestFile, 'utf8').trimEnd().split('\n').map(line => JSON.parse(line))
      : [];
  return { project, packages, env, pidFile, requests };
}
