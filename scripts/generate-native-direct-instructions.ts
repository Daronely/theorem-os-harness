// Keep the independent worker's plain-language instructions pinned to the hosted M4 contract.
import fs from 'node:fs';
import path from 'node:path';
import { buildResearchContext } from '../src/solver/modules/context';
import type { SolverRunState } from '../src/solver/archive';
import type { SolverProblem } from '../src/solver/problem';
import tutorial from '../rust/cli/src/startup/tutorial.json';
const worktree = '/theoremos-placeholder-worktree',
  project = worktree + '/' + tutorial.problem.projectRelative;
const tools = '/theoremos-placeholder-tools.native',
  envFile = '/theoremos-placeholder-environment.json';
const problem = {
  ...tutorial.problem,
  workspace: '',
  baseCommit: '1'.repeat(40),
  receiptDigest: '2'.repeat(64),
} as unknown as SolverProblem;
const state = { problem, workerCount: 1, failures: [], environmentDigest: '3'.repeat(64) } as unknown as SolverRunState;
const prompt = buildResearchContext(problem, state, {
  root: '/theoremos-placeholder-root',
  worktree,
  tools,
  taskText: 'Synthetic task',
  environment: { DEEPSCIENTIST_MATH_ENV_FILE: envFile },
  retrievalRoot: worktree,
  frozenContexts: { 'Submission.lean': 'example' },
}).instructions;
const template = prompt
  .replace(project + '/Submission.lean', '{{editable}}')
  .replaceAll("--file 'Submission.lean' --timeout-seconds", '{{proof-files}} --timeout-seconds')
  .replaceAll("'" + worktree + "/DECLARATIONS.jsonl'", '{{index}}')
  .replaceAll("'" + tools + "'", '{{command}}')
  .replaceAll("'" + project + "'", '{{project}}')
  .replaceAll("'" + worktree + "'", '{{workspace}}')
  .replaceAll(worktree, '{{worktree}}')
  .replaceAll(envFile, '{{environment}}');
const file = path.join(import.meta.dirname, '../rust/solver/src/direct-instructions.txt');
if (process.argv.includes('--check')) {
  if (fs.readFileSync(file, 'utf8') !== template) throw new Error('Native worker instructions differ from hosted M4.');
} else fs.writeFileSync(file, template);
