import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { expect, it } from 'vitest';
import { bootstrapLeanTask } from '../src/math/leanTask';
import { originalTacticSource, tryOriginalProofByTactics } from '../src/solver/originalProofTactics';
import { readSolverProblem } from '../src/solver/problem';
import { tacticBatteryProof } from '../src/solver/tacticBattery';

const definitions = `namespace Samples
def pairs : List Bool → Nat
  | [] => 0
  | [_] => 0
  | _ :: _ :: tail => 1 + pairs tail

def alongside : List Bool → List Bool → Nat
  | [], _ => 0
  | _, [] => 0
  | _ :: xs, _ :: ys => 1 + alongside xs ys
`;
const oldProof =
  tacticBatteryProof(false, true) +
  ' | (induction ‹_› <;> grind +locals) | ((first | clear ‹_› | revert ‹_›); induction ‹_› <;> grind +locals)';
const leanBin = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin');

it.each([
  '(pairs : Nat → Nat) : pairs 1 = 1',
  '(l : List Bool) : pairs l = alongside l l',
  ': "pairs" = "alongside"',
  ': True /- pairs -/',
  ': (let pairs := 1; pairs = 2)',
  '(l : List Bool) : later l = 0',
])('omits a shadowed, ambiguous, unreferenced or later function in %s', statement => {
  const source =
    definitions +
    '\ntheorem target ' +
    statement +
    ' := by sorry\n' +
    'def later : List Bool → Nat\n  | [] => 0\n  | _ :: xs => 1 + later xs\nend Samples\n';
  expect(originalTacticSource(source, ['Samples.target'], oldProof, true)).not.toContain('fun_induction');
});

it.runIf(fs.existsSync(path.join(leanBin, 'lean')))(
  'checks nested and simultaneous recursion under the original proof deadline',
  async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'original-function-induction-'));
    try {
      const source =
        definitions +
        `
theorem bound (xs : List Bool) : 2 * pairs xs ≤ xs.length := by sorry
theorem sharedBound (xs ys : List Bool) : alongside xs ys ≤ xs.length := by sorry
end Samples
`;
      const targets = ['Samples.bound', 'Samples.sharedBound'];
      const oldFile = path.join(root, 'Previous.lean');
      fs.writeFileSync(oldFile, originalTacticSource(source, targets, oldProof)!);
      const previous = spawnSync(path.join(leanBin, 'lean'), [oldFile], { encoding: 'utf8' });
      expect(previous.status).toBe(1);
      for (const name of ['bound', 'sharedBound']) {
        const line = source.split('\n').findIndex(text => text.startsWith('theorem ' + name + ' ')) + 1;
        expect(previous.stdout).toContain(`Previous.lean:${line}:`);
      }
      const workspace = path.join(root, 'work');
      const receipt = bootstrapLeanTask(workspace, { source, task: 'Check the two bounds.', environment: 'standard' });
      const problem = readSolverProblem(workspace, receipt.activeProblemPath);
      const check = await tryOriginalProofByTactics({
        problem,
        worktree: workspace,
        env: { ...process.env, PATH: leanBin + path.delimiter + process.env.PATH },
        timeoutMs: 5000,
      });
      expect(check?.passed).toBe(true);
      expect(check?.verification.results).toHaveLength(2);
      const invalid = source.replace('2 * pairs xs ≤ xs.length', '2 * pairs xs > xs.length');
      const rejected = path.join(root, 'Wrong.lean');
      fs.writeFileSync(rejected, originalTacticSource(invalid, targets, oldProof, true)!);
      const wrong = spawnSync(path.join(leanBin, 'lean'), [rejected], { encoding: 'utf8' });
      expect(wrong.status).toBe(1);
      expect(wrong.stdout).toMatch(/error:.*grind.*failed/);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  },
  15_000,
);
