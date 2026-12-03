import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { LOCAL_EXAMPLE_PROOF, LOCAL_EXAMPLE_STATEMENT } from '../src/math/localExample';
import type { MathematicsVerifierBatchRequest } from '../src/math/verifier';
import { solverSourceDigest } from '../src/solver/modules/evidence';
import { git } from '../src/solver/problem';
import { createSavedEditCheck } from '../src/solver/savedEditCheck';
import { withVerificationCheckpoints } from '../src/solver/verificationCheckpoint';
import { localExample } from './helpers/solver';
import { failedBatch, verifiedBatch } from './helpers/verifier';

const host = vi.hoisted(() => ({ verify: vi.fn() }));
vi.mock('../src/math/verifier', async original => ({
  ...(await original<typeof import('../src/math/verifier')>()),
  checkManyFormalVerifications: host.verify,
}));

describe('checking saved edits in a disposable checkout', () => {
  const roots: string[] = [];
  afterEach(() => {
    for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
    vi.restoreAllMocks();
    host.verify.mockReset();
  });
  function fixture(signal?: AbortSignal) {
    const { directory, workspace, problem } = localExample('saved-edit-check-');
    roots.push(directory);
    const file = path.join(workspace, problem.projectRelative, 'Submission.lean');
    const check = createSavedEditCheck({
      problem,
      worktree: workspace,
      env: { PATH: '/usr/bin:/bin' },
      signal,
      timeoutMs: 10_000,
    });
    return { workspace, problem, file, check };
  }
  const verified = (request: MathematicsVerifierBatchRequest) => verifiedBatch(request, { sessionId: 'fixture' });

  it('returns only the matching digest, without moving HEAD, staging the proof or recording a checkpoint', async () => {
    const { workspace, problem, file, check } = fixture();
    expect(await check()).toBeUndefined();
    fs.writeFileSync(file, LOCAL_EXAMPLE_STATEMENT.replace('by sorry', 'by rfl'));
    expect(await check()).toBeUndefined();
    expect(host.verify).not.toHaveBeenCalled();
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF + '-- a comment about sorry\n');
    const digest = solverSourceDigest(problem, workspace);
    host.verify.mockImplementation((request: MathematicsVerifierBatchRequest) => {
      expect(request.projectRoot).not.toBe(path.dirname(file));
      expect(fs.readFileSync(path.join(request.projectRoot, 'Submission.lean'))).toEqual(fs.readFileSync(file));
      return verified(request);
    });
    const changes = git(workspace, ['status', '--porcelain']);
    const emit = vi.fn(),
      save = vi.fn();
    expect(
      await withVerificationCheckpoints(
        { checkpoints: [], environmentDigest: 'env', problemReceiptDigest: problem.receiptDigest, save, emit },
        check,
      ),
    ).toBe(digest);
    expect(await check()).toBeUndefined();
    expect(host.verify).toHaveBeenCalledOnce();
    expect(emit).not.toHaveBeenCalled();
    expect(save).not.toHaveBeenCalled();
    expect(git(workspace, ['rev-parse', 'HEAD'])).toBe(problem.baseCommit);
    expect(git(workspace, ['status', '--porcelain'])).toBe(changes);
    expect(git(workspace, ['worktree', 'list', '--porcelain']).match(/^worktree /gmu)).toHaveLength(1);
  });

  it('rejects source changed during verification, even without another event', async () => {
    const { file, check } = fixture();
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF);
    host.verify.mockImplementation((request: MathematicsVerifierBatchRequest) => {
      fs.writeFileSync(file, LOCAL_EXAMPLE_STATEMENT);
      return verified(request);
    });
    expect(await check()).toBeUndefined();
    expect(host.verify).toHaveBeenCalledOnce();
  });

  it('coalesces overlapping edits, checks the newest bytes serially, and deduplicates failed versions', async () => {
    const { workspace, problem, file, check } = fixture();
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF);
    let called!: () => void, release!: () => void;
    const started = new Promise<void>(resolve => {
      called = resolve;
    });
    const paused = new Promise<void>(resolve => {
      release = resolve;
    });
    host.verify
      .mockImplementationOnce(async (request: MathematicsVerifierBatchRequest) => {
        called();
        await paused;
        return failedBatch(verified(request), { stdoutPreview: () => 'remaining goals' });
      })
      .mockImplementation(verified);
    const checking = check();
    await started;
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF + '-- newer edit\n');
    expect(check()).toBe(checking);
    expect(check()).toBe(checking);
    expect(host.verify).toHaveBeenCalledOnce();
    release();
    expect(await checking).toBe(solverSourceDigest(problem, workspace));
    expect(host.verify).toHaveBeenCalledTimes(2);
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF);
    expect(await check()).toBeUndefined();
    expect(host.verify).toHaveBeenCalledTimes(2);
  });

  it('rejects changes outside ownership, linked files and a changed declaration', async () => {
    const { workspace, file, check } = fixture();
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF);
    const outside = path.join(workspace, 'unowned.txt');
    fs.writeFileSync(outside, LOCAL_EXAMPLE_PROOF);
    expect(await check()).toBeUndefined();
    fs.unlinkSync(file);
    fs.symlinkSync(outside, file);
    expect(await check()).toBeUndefined();
    fs.unlinkSync(outside);
    fs.unlinkSync(file);
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF.replace('add_zero', 'different_statement'));
    expect(await check()).toBeUndefined();
    expect(host.verify).not.toHaveBeenCalled();
  });

  it.each(['caller', 'deadline', 'cleanup'] as const)('handles %s during verification', async cause => {
    const controller = new AbortController(),
      timer = new AbortController();
    const { file, check } = fixture(controller.signal);
    vi.spyOn(AbortSignal, 'timeout').mockReturnValueOnce(timer.signal);
    fs.writeFileSync(file, LOCAL_EXAMPLE_PROOF);
    host.verify.mockImplementation((request: MathematicsVerifierBatchRequest) => {
      (cause === 'deadline' ? timer : controller).abort();
      const result = verified(request);
      if (cause === 'cleanup') result.results[0].cleanupError = 'cleanup incomplete';
      return result;
    });
    if (cause === 'cleanup') await expect(check()).rejects.toThrow('cleanup incomplete');
    else expect(await check()).toBeUndefined();
    expect(host.verify).toHaveBeenCalledOnce();
  });
});
