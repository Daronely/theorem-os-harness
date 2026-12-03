import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { expect, it } from 'vitest';
import { bootstrapLeanTask } from '../src/math/leanTask';
import { originalTacticSource, tryOriginalProofByTactics } from '../src/solver/originalProofTactics';
import { readSolverProblem } from '../src/solver/problem';
import { tacticBatteryProof } from '../src/solver/tacticBattery';

const leanBin = path.join(os.homedir(), '.elan/toolchains/leanprover--lean4---v4.36.0/bin');
const source = `def walk : List Bool → Nat → Nat
  | [], acc => acc
  | _ :: rest, acc => walk rest (acc + 1)

theorem counts (xs : List Bool) (acc : Nat) : walk xs acc = xs.length + acc := by sorry

def twiceCount : Nat → Nat
  | 0 => 0
  | n+1 => twiceCount n + 2

theorem doubles (n : Nat) (_tag : Bool) : twiceCount n = n + n := by sorry
`;

it.runIf(fs.existsSync(path.join(leanBin, 'lean')))(
  'proves recursive goals with a changing or irrelevant trailing parameter',
  async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'original-induction-'));
    try {
      const before = originalTacticSource(
        source,
        ['counts', 'doubles'],
        tacticBatteryProof(false, true) + ' | (induction ‹_› <;> grind +locals)',
      );
      const oldFile = path.join(root, 'Previous.lean');
      fs.writeFileSync(oldFile, before!);
      const previous = spawnSync(path.join(leanBin, 'lean'), [oldFile], { encoding: 'utf8' });
      expect(previous.status).toBe(1);
      for (const name of ['counts', 'doubles']) {
        const line = source.split('\n').findIndex(text => text.startsWith(`theorem ${name} `)) + 1;
        expect(previous.stdout).toContain(`Previous.lean:${line}:`);
      }

      const workspace = path.join(root, 'work');
      const receipt = bootstrapLeanTask(workspace, {
        source,
        task: 'Check both counting identities.',
        environment: 'standard',
      });
      const problem = readSolverProblem(workspace, receipt.activeProblemPath);
      const check = await tryOriginalProofByTactics({
        problem,
        worktree: workspace,
        env: { ...process.env, PATH: leanBin + path.delimiter + process.env.PATH },
        timeoutMs: 5000,
      });
      expect(check?.passed).toBe(true);
      expect(check?.verification.results).toHaveLength(2);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  },
  15_000,
);
