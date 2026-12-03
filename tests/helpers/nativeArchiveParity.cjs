const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const legacy = require(path.join(process.argv[2], 'legacy.cjs'));
const native = require(path.join(process.argv[2], 'native.cjs'));
assert.equal(legacy.nativeProcess, undefined);
assert.ok(native.nativeProcess);

const state = {
  schema: 'deepscientist.math.solver.v1',
  runId: 'fixture',
  worktree: process.cwd(),
  phase: 'running',
  turns: 0,
  model: 'fixture',
  effort: 'high',
  taskDigest: 'task',
  buildDigest: 'build',
  environmentDigest: 'environment',
  evaluatorDigest: 'evaluator',
  problem: { workspace: process.cwd(), receiptDigest: 'receipt' },
  previousThreadIds: ['历史', '😀'],
};
const file = 'state.json';
const nativeFile = 'native-state.json';
legacy.writeSolverRunState(file, state);
native.writeSolverRunState(nativeFile, state);
assert.deepEqual(fs.readFileSync(file), fs.readFileSync(nativeFile));
assert.deepEqual(native.readSolverRunState(file), legacy.readSolverRunState(nativeFile));
const stat = () => fs.statSync(nativeFile, { bigint: true });
const first = stat();
assert.equal(Number(first.mode & 0o777n), 0o600);
native.writeSolverRunState(nativeFile, state);
assert.equal(stat().ino, first.ino);
native.writeSolverRunState('other-state.json', state);
native.writeSolverRunState(nativeFile, state);
assert.equal(stat().ino, first.ino);

state.previousThreadIds.push('third');
native.writeSolverRunState(nativeFile, state);
assert.notEqual(stat().ino, first.ino);
assert.deepEqual(legacy.readSolverRunState(nativeFile).previousThreadIds, state.previousThreadIds);
fs.writeFileSync('replacement', '{}');
fs.renameSync('replacement', nativeFile);
native.writeSolverRunState(nativeFile, state);
assert.deepEqual(native.readSolverRunState(nativeFile).previousThreadIds, state.previousThreadIds);

const saved = fs.readFileSync(nativeFile);
fs.writeFileSync('bom', Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), saved]));
assert.deepEqual(native.readSolverRunState('bom'), legacy.readSolverRunState('bom'));
fs.writeFileSync('bad-utf8', Buffer.from([0xff]));
assert.throws(() => native.readSolverRunState('bad-utf8'), { code: 'ERR_ENCODING_INVALID_ENCODED_DATA' });
assert.throws(() => native.readSolverRunState('missing'), { code: 'ENOENT' });
fs.writeFileSync('bad-schema', '{}');
assert.throws(() => native.readSolverRunState('bad-schema'), /math_resume_state_invalid/);
for (const [name, link] of [
  ['symlink', fs.symlinkSync],
  ['hardlink', fs.linkSync],
]) {
  link(nativeFile, name);
  if (name === 'symlink') assert.throws(() => native.readSolverRunState(name), { code: 'ELOOP' });
  else assert.throws(() => native.readSolverRunState(name), /math_runtime_integrity/);
  native.writeSolverRunState(name, { ...state, turns: 7 });
  assert.equal(legacy.readSolverRunState(name).turns, 7);
  assert.deepEqual(fs.readFileSync(nativeFile), saved);
}
