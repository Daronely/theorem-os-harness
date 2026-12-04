// A disposable real tutorial and its hosted reference context for the Rust integration test.
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { bootstrapLocalExample } from '../../src/math/localExample';
import { readSolverProblem } from '../../src/solver/problem';
import { buildResearchContext } from '../../src/solver/modules/context';
import type { SolverRunState } from '../../src/solver/archive';
import { harnessReadRoots, hostPrivateRoots } from '../../src/runtime/harnessProcess';
import { mathWorkerPermissionConfig } from '../../src/runtime/codexSession';

const dir = process.argv[2]!,
  home = process.env.HOME!;
const worktree = path.join(home, "worker '甲' {{editable}}");
const tools = path.join(home, 'bin-tools', 'worker.native');
const profile = path.join(home, '.config', 'run', 'runtime');
const envFile = path.join(dir, 'environment-solver.json');
const executable = path.join(home, 'bin-tools', 'codex');
fs.mkdirSync(path.dirname(tools), { recursive: true });
fs.writeFileSync(executable, '#!/usr/bin/env fake-interpreter\n');
fs.mkdirSync(path.join(profile, 'tmp'), { recursive: true });
fs.writeFileSync(path.join(home, '.config', 'key.json'), 'private');
fs.mkdirSync(path.join(home, '.ssh'), { recursive: true });
fs.mkdirSync(path.join(dir, 'shared', 'tools'), { recursive: true });
fs.mkdirSync(path.join(home, 'extra'));
fs.symlinkSync(path.join(dir, 'shared', 'tools'), path.join(home, 'extra', 'dependency'));
fs.symlinkSync(path.join(dir, 'shared'), path.join(home, 'private-link'));
const receipt = bootstrapLocalExample(worktree);
const problem = readSolverProblem(worktree, receipt.activeProblemPath);
const state = {
  problem,
  workerCount: 1,
  coordination: 'independent',
  failures: [],
  environmentDigest: 'a'.repeat(64),
} as unknown as SolverRunState;
const taskText = 'Compare a disposable tutorial.\n任务 🧮';
const env = { PATH: '/usr/bin', DEEPSCIENTIST_MATH_ENV_FILE: envFile, ELAN_HOME: path.join(home, '.elan') };
const hidden = [path.join(home, 'fixture-cache'), dir];
const readable = [path.dirname(tools), path.join(home, 'extra')];
// Bun derives userInfo().homedir from HOME in a fixture with a synthetic home.
// Supply the POSIX account home that the standalone worker also masks.
const homes = [
  home,
  execFileSync('getent', ['passwd', String(process.getuid!())], { encoding: 'utf8' }).split(':')[5]!,
];
const expectedPermissions = mathWorkerPermissionConfig(
  worktree,
  hidden,
  hostPrivateRoots(
    [worktree, path.join(profile, 'tmp')],
    harnessReadRoots(env, [worktree], executable, readable, homes),
    homes,
  ),
);
const expected = (feedback?: string) => {
  const { instructions, message, manifest } = buildResearchContext(problem, state, {
    root: dir,
    worktree,
    tools,
    environment: env,
    taskText,
    sourceFeedback: feedback,
    retrievalRoot: worktree,
  });
  return { instructions, message, manifest };
};
const feedback = 'An offline fixture diagnostic.\nA second line.';
console.log(
  JSON.stringify({
    state,
    worktree,
    tools,
    envFile,
    executable,
    profile,
    hidden,
    readable,
    env,
    taskText,
    feedback,
    expected: expected(),
    withFeedback: expected(feedback),
    expectedPermissions,
  }),
);
