import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { inspectLeanEvalObligations } from '../src/math/leanEvalAdapter';

const addon: { exports: { leanEvalObligations?: typeof inspectLeanEvalObligations } } = { exports: {} };
process.dlopen(
  addon,
  path.resolve(process.env.THEOREMOS_TEST_PROCESS_ADDON ?? 'target/release/libtheoremos_process.so'),
);
const native = addon.exports.leanEvalObligations!;
const id = 'fixture';
const config = {
  challenge_module: 'Challenge',
  solution_module: 'Solution',
  theorem_names: ['Public.sample'],
  definition_names: [],
  permitted_axioms: ['propext', 'Classical.choice', 'Quot.sound'],
  enable_nanoda: true,
};
const body = 'theorem sample (α : Type) (x : α) : x = x := by sorry';
const hole = { name: 'Public.sample', basename: 'sample', kind: 'theorem', body };
const metadata = { id, module: 'Fixture', holes: [hole] };
const template = 'namespace Submission\n' + body + '\nend Submission';
const lake = 'name = "fixture"\ntestDriver = "workspace_test"\ndefaultTargets = ["Challenge","Solution","Submission"]';
const args: Parameters<typeof native> = [
  id,
  JSON.stringify(config),
  JSON.stringify(metadata),
  body,
  template,
  lake,
  'leanprover/lean4:v4.34.1',
];
const outcome = (fn: typeof native, input: Parameters<typeof native>) => {
  try {
    return { result: fn(...input) };
  } catch (e) {
    return { error: (e as Error).message };
  }
};
let passed = 0,
  rejected = 0;
function compare(input: Parameters<typeof native>, label: string) {
  const original = outcome(inspectLeanEvalObligations, input);
  assert.deepEqual(outcome(native, input), original, label);
  if (original.result) passed++;
  else rejected++;
}
compare(args, 'valid fixture');
for (const [index, value] of [
  [1, JSON.stringify({ ...config, permitted_axioms: ['sorryAx'] })],
  [1, JSON.stringify({ ...config, theorem_names: ['A.sample', 'B.sample'] })],
  [2, JSON.stringify({ ...metadata, holes: [{ ...hole, kind: 'def' }] })],
  [2, JSON.stringify({ ...metadata, holes: [{ ...hole, body: body.replace('x = x', 'False') }] })],
  [3, body.replace(': x = x', ': False')],
  [4, template.replace('namespace Submission', '/- namespace Submission -/\nnamespace Other')],
  [4, template + '\ntheorem escaped : True := by trivial'],
  [5, lake.replace('workspace_test', 'changed')],
  [6, ''],
] as const) {
  const input: Parameters<typeof native> = [...args];
  input[index] = value;
  compare(input, 'changed input ' + index);
}
assert.equal(passed, 1);
assert.equal(rejected, 9);
if (process.argv[2]) {
  const projects = path.join(path.resolve(process.argv[2]), 'generated');
  for (const dir of fs.readdirSync(projects, { withFileTypes: true })) {
    if (!dir.isDirectory()) continue;
    const read = (file: string) => fs.readFileSync(path.join(projects, dir.name, file), 'utf8');
    if (!fs.existsSync(path.join(projects, dir.name, 'config.json'))) continue;
    compare(
      [
        dir.name,
        read('config.json'),
        read('holes.json'),
        read('Challenge.lean').trim(),
        read('Submission.lean'),
        read('lakefile.toml'),
        read('lean-toolchain'),
      ],
      dir.name,
    );
  }
}
console.log(
  'Lean-Eval public binding parity: ' + passed + ' accepted and ' + rejected + ' rejected with matching diagnostics.',
);
