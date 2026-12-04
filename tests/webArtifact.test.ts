import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createWebArtifactSampler, readWebResultProof } from '../apps/web/worker';
import { webArtifactMaxBytes, type WebArtifact } from '../apps/web/shared';

describe('live web Lean candidates without model calls', () => {
  let directory: string;
  let output: string;
  let artifacts: WebArtifact[];
  const source = 'theorem example : True := by sorry\n';
  const candidate = 'theorem example : True := by trivial\n';
  const roots: string[] = [];
  const temporary = () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-artifact-'));
    roots.push(root);
    return root;
  };
  const file = (result = output) => path.join(`${result}.runtime`, 'worktree', 'generated/problem/Submission.lean');
  const write = (text: string | Buffer, target = file()) => {
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, text);
    return target;
  };
  const sampler = (result = output, apiKey = 'sk-local-test-only') =>
    createWebArtifactSampler({
      directory,
      output: result,
      source,
      apiKey,
      onArtifact: artifact => artifacts.push(artifact),
    });
  beforeEach(() => {
    directory = temporary();
    output = path.join(directory, 'result.json');
    artifacts = [];
  });
  afterEach(() => {
    vi.restoreAllMocks();
    roots.splice(0).forEach(root => fs.rmSync(root, { recursive: true, force: true }));
  });

  it('publishes changed source once and always identifies it as an unaccepted candidate', () => {
    const { sample } = sampler();
    sample();
    write(source);
    sample();
    expect(artifacts).toEqual([]);
    write(candidate);
    sample();
    sample();
    expect(artifacts).toHaveLength(1);
    expect(artifacts[0]).toEqual({
      source: candidate,
      workerId: 'solver',
      capturedAt: expect.stringMatching(/^\d{4}-\d\d-\d\dT.*Z$/),
      status: 'candidate',
    });
    write(source);
    sample();
    expect(artifacts.at(-1)?.source).toBe(source);
    expect(artifacts.every(artifact => artifact.status === 'candidate')).toBe(true);
  });

  it('never samples another worktree or arbitrary directory', () => {
    write(candidate, path.join(`${output}.runtime`, 'worktree-2', 'generated/problem/Submission.lean'));
    const arbitrary = path.join(directory, 'unexpected/generated/problem');
    fs.mkdirSync(arbitrary, { recursive: true });
    fs.writeFileSync(path.join(arbitrary, 'Submission.lean'), candidate);
    sampler().sample();
    expect(artifacts).toEqual([]);
  });

  it.each(['file', 'parent', 'worktree', 'runtime'] as const)(
    'rejects a symlink at the %s boundary even when it points inside the run',
    kind => {
      write(candidate);
      const target =
        kind === 'file'
          ? file()
          : kind === 'parent'
            ? path.dirname(file())
            : kind === 'worktree'
              ? path.join(output + '.runtime', 'worktree')
              : output + '.runtime';
      const moved = path.join(directory, 'moved');
      fs.renameSync(target, moved);
      fs.symlinkSync(moved, target, kind === 'file' ? 'file' : 'dir');
      sampler().sample();
      expect(artifacts).toEqual([]);
    },
  );

  it('rejects escaping paths, external symlinks and hardlinks', () => {
    const external = path.join(temporary(), 'result.json');
    const externalFile = write(candidate, file(external));
    sampler(external).sample();
    expect(artifacts).toEqual([]);
    fs.mkdirSync(path.dirname(file()), { recursive: true });
    fs.symlinkSync(externalFile, file());
    sampler().sample();
    expect(artifacts).toEqual([]);
    fs.unlinkSync(file());
    fs.linkSync(externalFile, file());
    sampler().sample();
    expect(artifacts).toEqual([]);
  });

  it('rejects a directory replaced by a symlink between inspection and opening the file', () => {
    write(candidate);
    const external = path.join(temporary(), 'result.json');
    write('-- private outside the run\n', file(external));
    const localTree = path.join(output + '.runtime', 'worktree');
    const externalTree = path.join(external + '.runtime', 'worktree');
    const open = fs.openSync;
    vi.spyOn(fs, 'openSync').mockImplementation((target, flags, mode) => {
      if (target === file()) {
        fs.renameSync(localTree, localTree + '-moved');
        fs.symlinkSync(externalTree, localTree, 'dir');
      }
      return open(target, flags, mode);
    });
    sampler().sample();
    expect(artifacts).toEqual([]);
  });

  it.each(['empty', 'invalid utf8', 'oversized ascii', 'oversized utf8', 'directory'] as const)(
    'ignores %s files and preserves the latest usable candidate',
    kind => {
      const { sample } = sampler();
      write(candidate);
      sample();
      if (kind === 'directory') {
        fs.unlinkSync(file());
        fs.mkdirSync(file());
      } else
        write(
          kind === 'empty'
            ? ''
            : kind === 'invalid utf8'
              ? Buffer.from([0xff, 0xfe])
              : kind === 'oversized utf8'
                ? '\u8bc1'.repeat(Math.floor(webArtifactMaxBytes / 3) + 1)
                : 'x'.repeat(webArtifactMaxBytes + 1),
        );
      sample();
      expect(artifacts).toHaveLength(1);
      expect(artifacts[0].source).toBe(candidate);
    },
  );

  it('redacts the key before publishing source and enforces the byte limit after redaction', () => {
    const key = 'sk-quote-"-slash-\\-secret';
    write(`-- ${key}\n${candidate}`);
    sampler(output, key).sample();
    expect(artifacts).toHaveLength(1);
    expect(artifacts[0].source).toBe(`-- [REDACTED]\n${candidate}`);
    expect(JSON.stringify(artifacts)).not.toContain(JSON.stringify(key).slice(1, -1));
    artifacts = [];
    write('12345678'.repeat(webArtifactMaxBytes / 8));
    sampler(output, '12345678').sample();
    expect(artifacts).toEqual([]);
  });

  it.each(['incomplete', 'limit_reached', 'runtime_error'])(
    'retains the current round’s last safe source when %s has no passing check',
    status => {
      const key = 'sk-candidate-only';
      const round = sampler(output, key);
      write(`-- ${key}\n${candidate}`);
      round.sample();
      fs.unlinkSync(file());
      const proof = readWebResultProof({
        directory,
        workspace: path.join(directory, 'workspace'),
        status,
        state: { worktree: path.join(`${output}.runtime`, 'worktree') },
        artifact: round.latest,
      });
      expect(proof).toBe(`-- [REDACTED]\n${candidate}`);
      expect(proof).not.toContain('sorry');
      expect(proof).not.toContain(key);
    },
  );

  it('returns the source of a library round that stopped before producing a candidate', () => {
    const first = sampler();
    write(candidate);
    first.sample();
    expect(first.latest?.source).toBe(candidate);

    const nextOutput = path.join(directory, 'rounds/1/result.json');
    const next = sampler(nextOutput);
    write(source, file(nextOutput));
    next.sample();
    expect(artifacts.map(artifact => artifact.source)).toEqual([candidate]);
    expect(
      readWebResultProof({
        directory,
        workspace: path.join(directory, 'workspace'),
        status: 'limit_reached',
        state: { worktree: path.join(`${nextOutput}.runtime`, 'worktree') },
        artifact: next.latest,
      }),
    ).toBe(source);
  });

  it('uses the worktree source when the candidate passed its check', () => {
    write(candidate);
    expect(
      readWebResultProof({
        directory,
        workspace: path.join(directory, 'workspace'),
        status: 'limit_reached',
        state: { worktree: path.join(output + '.runtime', 'worktree'), check: { passed: true } },
        artifact: { source, workerId: 'solver', capturedAt: new Date().toISOString(), status: 'candidate' },
      }),
    ).toBe(candidate);
  });

  it('uses the integrated accepted proof over every unaccepted snapshot', () => {
    const workspace = path.join(directory, 'workspace');
    fs.mkdirSync(path.join(workspace, 'generated/problem'), { recursive: true });
    fs.writeFileSync(path.join(workspace, 'generated/problem/Submission.lean'), candidate + '-- Integrated\n');
    write(candidate);
    expect(
      readWebResultProof({
        directory,
        workspace,
        status: 'evaluated_passed',
        state: { worktree: path.join(output + '.runtime', 'worktree') },
        artifact: { source, workerId: 'solver', capturedAt: new Date().toISOString(), status: 'candidate' },
      }),
    ).toBe(candidate + '-- Integrated\n');
  });

  it('still reads the worktree when no snapshot exists', () => {
    write(candidate);
    expect(
      readWebResultProof({
        directory,
        workspace: path.join(directory, 'workspace'),
        status: 'incomplete',
        state: { worktree: path.join(output + '.runtime', 'worktree') },
      }),
    ).toBe(candidate);
  });
});
