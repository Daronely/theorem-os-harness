// Compare the public benchmark's immutable source and baseline trees across bootstrap implementations.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readSolverProblem } from '../src/solver/problem';
import { validateCooperationPlan } from '../src/solver/planTool';
import { readImo2026BootstrapReceipt, verifyImo2026BootstrapReceipt } from '../src/math/imo2026Adapter';

const input = process.argv[2];
if (!input) throw new Error('Pass the path to the pinned public IMO2026 checkout.');
const source = fs.realpathSync(input);
const repo = fileURLToPath(new URL('..', import.meta.url));
const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-imo-')));
const native = path.join(repo, 'target/release/theorem-os');
const env = { ...process.env, GIT_AUTHOR_DATE: '2026-04-10T10:00:00Z', GIT_COMMITTER_DATE: '2026-04-10T10:00:00Z' };
try {
  for (let n = 1; n <= 6; n++) {
    const id = 'imo2026_q' + n;
    const records = [];
    for (const [index, entry] of [
      [process.execPath, path.join(repo, 'scripts/mathematics/bootstrapImo2026.ts')],
      [native, 'bootstrap-imo'],
    ].entries()) {
      const workspace = path.join(root, id, String(index));
      const receipt = path.join(root, id, 'copied' + index + '.json');
      const args = ['--repo', source, '--problem', id, '--workspace', workspace, '--receipt', receipt];
      const summary = JSON.parse(execFileSync(entry[0]!, [entry[1]!, ...args], { encoding: 'utf8', env }));
      assert.equal(summary.receiptPath, receipt);
      const original = readImo2026BootstrapReceipt(receipt);
      verifyImo2026BootstrapReceipt(original);
      assert.equal(fs.readFileSync(receipt, 'utf8'), fs.readFileSync(original.activeProblemPath, 'utf8'));
      const { workspaceRoot, projectRoot, activeProblemPath, createdAt, ...immutable } = original;
      assert.ok(createdAt > 0 && projectRoot.startsWith(workspaceRoot) && activeProblemPath.startsWith(workspaceRoot));
      records.push(immutable);
      const problem = readSolverProblem(workspace, receipt);
      const plan = {
        tasks: problem.targets.map((t, i) => ({
          id: 'goal' + i,
          kind: 'goal',
          objective: 'Check the public target.',
          theoremName: t.theoremName,
        })),
      };
      const nativePlan = () =>
        spawnSync(native, ['plan-validate', '--workspace', workspace], {
          input: JSON.stringify(plan),
          encoding: 'utf8',
          env,
        });
      const checked = nativePlan();
      assert.equal(checked.status, 0, checked.stdout + checked.stderr);
      assert.deepEqual(
        JSON.parse(checked.stdout),
        JSON.parse(JSON.stringify(validateCooperationPlan(plan, { problem }))),
      );
      fs.writeFileSync(activeProblemPath, JSON.stringify({ ...original, sourceSha256: '0'.repeat(64) }));
      const forged = nativePlan();
      assert.equal(forged.status, 1);
      assert.match(forged.stdout, /imo2026_source_hash_mismatch/);

      if (index === 1)
        assert.match(
          spawnSync(entry[0]!, [entry[1]!, ...args], { encoding: 'utf8', env }).stderr,
          /imo2026_workspace_must_be_fresh/,
        );
    }
    assert.deepEqual(records[1], records[0]);
  }
  console.log(
    'All six pinned IMO2026 workspaces have matching baseline commits, contracts and receipts, and pass the original verifier.',
  );
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
