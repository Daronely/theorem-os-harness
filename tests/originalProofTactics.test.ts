import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { git, committedSource } from '../src/solver/problem';
import { originalTacticSource, tryOriginalProofByTactics } from '../src/solver/originalProofTactics';
import { withVerificationCheckpoints } from '../src/solver/verificationCheckpoint';
import { localExample } from './helpers/solver';
import { failedBatch, verifiedBatch } from './helpers/verifier';
import type { MathematicsVerifierBatchRequest } from '../src/math/verifier';

const host = vi.hoisted(() => ({ verify: vi.fn() }));
vi.mock('../src/math/verifier', async original => ({
  ...(await original<typeof import('../src/math/verifier')>()),
  checkManyFormalVerifications: host.verify,
}));

describe('original theorem tactic preflight', () => {
  const roots: string[] = [];
  afterEach(() => {
    for (const root of roots.splice(0)) fs.rmSync(root, { recursive: true, force: true });
    host.verify.mockReset();
  });

  it('replaces only selected bare placeholders and preserves comments and other declarations', () => {
    const source =
      'namespace A\ntheorem x : True := by /- in proof -/ sorry -- keep\nend A\n' +
      'namespace B\ntheorem x : True := by sorry\nlemma y : True := sorry\n' +
      'theorem z : True := by\n  first | sorry\nend B\n';
    expect(originalTacticSource(source, ['A.x', 'B.y', 'B.z'], 'by trivial')).toEqual(
      source
        .replace('in proof -/ sorry', 'in proof -/ trivial')
        .replace('lemma y : True := sorry', 'lemma y : True := by trivial'),
    );
    expect(originalTacticSource(source, ['x', 'B.z'], 'by trivial')).toBeUndefined();
  });

  it('propagates a failed verifier checkout cleanup', async () => {
    const { directory, workspace, problem } = localExample('original-proof-cleanup-');
    roots.push(directory);
    host.verify.mockImplementation((request: MathematicsVerifierBatchRequest) => {
      const result = verifiedBatch(request, { sessionId: 'fixture' });
      result.results[0].cleanupError = 'Formal verification cleanup incomplete: fixture';
      return result;
    });
    await expect(
      tryOriginalProofByTactics({ problem, worktree: workspace, env: { PATH: '/usr/bin:/bin' }, timeoutMs: 5000 }),
    ).rejects.toThrow('Formal verification cleanup incomplete: fixture');
  });

  it.each(['trial deadline', 'caller'] as const)('leaves the seed intact when cancelled by the %s', async cause => {
    const { directory, workspace, problem } = localExample('original-proof-timeout-');
    roots.push(directory);
    const deadline = new AbortController();
    const caller = new AbortController();
    const stop = new Error(cause);
    const timer = vi.spyOn(AbortSignal, 'timeout').mockReturnValueOnce(deadline.signal);
    host.verify.mockImplementationOnce((_request, options: { signal: AbortSignal }) => {
      (cause === 'caller' ? caller : deadline).abort(stop);
      options.signal.throwIfAborted();
    });
    try {
      const running = tryOriginalProofByTactics({
        problem,
        worktree: workspace,
        env: {},
        signal: caller.signal,
        timeoutMs: 5000,
      });
      if (cause === 'caller') await expect(running).rejects.toBe(stop);
      else expect(await running).toBeUndefined();
      expect(host.verify).toHaveBeenCalledOnce();
      expect(git(workspace, ['rev-parse', 'HEAD'])).toBe(problem.baseCommit);
      expect(git(workspace, ['worktree', 'list', '--porcelain']).match(/^worktree /gm)).toHaveLength(1);
    } finally {
      timer.mockRestore();
    }
  });

  it.each([true, false])('returns only a checked candidate and preserves the seed (verified=%s)', async passed => {
    const { directory, workspace, problem } = localExample('original-proof-tactics-');
    roots.push(directory);
    git(workspace, [
      '-c',
      'user.name=Test',
      '-c',
      'user.email=test@localhost',
      'commit',
      '--allow-empty',
      '-m',
      'seed',
    ]);
    const seed = git(workspace, ['rev-parse', 'HEAD']);
    const file = path.join(problem.projectRelative, 'Submission.lean');
    const bytes = fs.readFileSync(path.join(workspace, file));
    const emit = vi.fn(),
      save = vi.fn();
    host.verify.mockImplementation((request: MathematicsVerifierBatchRequest) => {
      expect(request.projectRoot).not.toBe(path.join(workspace, problem.projectRelative));
      const candidate = fs.readFileSync(path.join(request.projectRoot, 'Submission.lean'), 'utf8');
      expect(candidate).not.toContain('sorry');
      expect(candidate).toContain('by first');
      const result = verifiedBatch(request, { sessionId: 'fixture' });
      return passed ? result : failedBatch(result, { stdoutPreview: () => 'remaining goals' });
    });
    const result = await withVerificationCheckpoints(
      { checkpoints: [], environmentDigest: 'env', problemReceiptDigest: problem.receiptDigest, save, emit },
      () =>
        tryOriginalProofByTactics({ problem, worktree: workspace, env: { PATH: '/usr/bin:/bin' }, timeoutMs: 5000 }),
    );
    expect(host.verify).toHaveBeenCalledTimes(1);
    expect(emit).not.toHaveBeenCalled();
    expect(save).not.toHaveBeenCalled();
    expect(git(workspace, ['rev-parse', 'HEAD'])).toBe(seed);
    expect(fs.readFileSync(path.join(workspace, file))).toEqual(bytes);
    expect(git(workspace, ['worktree', 'list', '--porcelain']).match(/^worktree /gm)).toHaveLength(1);
    if (passed) {
      expect(result?.passed).toBe(true);
      expect(git(workspace, ['rev-parse', result!.commit + '^'])).toBe(seed);
      expect(committedSource(workspace, result!.commit, file)).toContain('by first');
    } else expect(result).toBeUndefined();
  });
});
