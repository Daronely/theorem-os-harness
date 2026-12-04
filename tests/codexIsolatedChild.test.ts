import './helpers/nativeReferenceAddon';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { describe, expect, it } from 'vitest';
import { nativeProcess } from '../src/math/nativeProcess';
import type { HarnessProcessIdentity } from '../src/math/mathProcessIdentity';

describe.skipIf(!nativeProcess)('Rust Codex launcher with inherited sandbox descriptors', () => {
  async function run(program: string, args: string[], fds: number[], observe: boolean) {
    const messages: string[] = [];
    const received = Promise.withResolvers<void>();
    const drained = Promise.withResolvers<void>();
    const identity = Promise.withResolvers<{ identity?: HarnessProcessIdentity; error?: string }>();
    const input = new nativeProcess!.CodexStdin(() => {});
    const output = new nativeProcess!.CodexStdout((frames, eof) => {
      messages.push(...frames.map(f => Buffer.from(f).toString()));
      if (eof || frames.length) received.resolve();
      if (eof) drained.resolve();
    });
    const exited = Promise.withResolvers<void>();
    const child = new nativeProcess!.CodexChild(
      program,
      { PATH: '/usr/bin:/bin' },
      input,
      output,
      () => exited.resolve(),
      { args, descriptors: fds, ...(observe ? { infoDescriptor: 3 + fds.length } : {}) },
      observe ? identity.resolve : undefined,
    );
    input.spawned();
    output.spawned();
    try {
      if (observe) await received.promise;
      else await exited.promise;
      const report = observe ? await identity.promise : undefined;
      const active = report?.identity && nativeProcess!.confirm(report.identity);
      await child.stop();
      await exited.promise;
      await drained.promise;
      return { messages, report, active, confirmed: await child.confirm() };
    } finally {
      await child.stop();
      input.close();
      output.close();
    }
  }

  it('passes a pinned directory descriptor and verifies the Bubblewrap namespace has exited', async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'codex-role-mount-'));
    fs.writeFileSync(path.join(root, 'marker'), 'pinned package\n');
    const fd = fs.openSync(root, fs.constants.O_RDONLY | fs.constants.O_DIRECTORY);
    try {
      const result = await run(
        '/usr/bin/bwrap',
        [
          '--info-fd',
          '4',
          '--unshare-user',
          '--unshare-pid',
          '--new-session',
          '--ro-bind',
          '/',
          '/',
          '--proc',
          '/proc',
          '--ro-bind',
          '/proc/self/fd/3',
          '/mnt',
          '--',
          '/bin/sh',
          '-c',
          'cat /mnt/marker; exec sleep 60',
        ],
        [fd],
        true,
      );
      expect(result.messages).toEqual(['pinned package']);
      expect(result.report?.identity).toMatchObject({ schema: 'theorem-os.harness-process-identity.v1' });
      expect(result.active).toMatchObject({ status: 'unconfirmed', reason: 'process-group-active' });
      expect(result.confirmed).toEqual({ status: 'stopped' });
    } finally {
      fs.closeSync(fd);
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  it('passes only the requested files in their declared order when the launcher has no namespace report', async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'codex-role-fds-'));
    const [first, second] = ['first', 'second'].map(marker => {
      const file = path.join(root, marker);
      fs.writeFileSync(file, marker + '\n');
      return fs.openSync(file, 'r');
    });
    try {
      const result = await run('/bin/sh', ['-c', 'cat <&3; cat <&4'], [second, first], false);
      expect(result.messages).toEqual(['second', 'first']);
      expect(result.confirmed).toEqual({ status: 'stopped' });
    } finally {
      fs.closeSync(first);
      fs.closeSync(second);
      fs.rmSync(root, { recursive: true, force: true });
    }
  });

  it.each([
    ['printf "{}" >&3', 'math_harness_process_identity_invalid'],
    [':', 'math_harness_process_identity_unavailable'],
  ])('does not confirm a cleanly exited launcher whose namespace cannot be identified (%s)', async (script, reason) => {
    const result = await run('/bin/sh', ['-c', script], [], true);
    expect(result.report?.error).toContain(reason);
    expect(result.confirmed).toEqual({ status: 'unconfirmed', reason: 'process-identity-unavailable' });
  });
});
