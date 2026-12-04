import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { checkResolvedLeanToolchainReadiness, type LeanToolchainReadiness } from '../src/math/leanToolchainReadiness';

const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
describe.skipIf(!addon)('native readiness for a frozen toolchain', () => {
  const handle = {
    exports: {} as {
      leanToolchainReadiness(root: string, env: NodeJS.ProcessEnv, ms?: number): LeanToolchainReadiness;
    },
  };
  let root: string;
  let env: NodeJS.ProcessEnv;
  beforeEach(() => {
    if (!handle.exports.leanToolchainReadiness) process.dlopen(handle, addon!);
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'lean-probe-'));
    env = { PATH: root, CHECK_ROOT: root, CHECK_ARG: '--version' };
    fs.writeFileSync(path.join(root, 'lean-toolchain'), 'leanprover/lean4:v4.33.0-rc1\n');
    fs.writeFileSync(path.join(root, 'lake'), '', { mode: 0o700 });
  });
  afterEach(() => fs.rmSync(root, { recursive: true, force: true }));
  const compiler = (body: string) => fs.writeFileSync(path.join(root, 'lean'), '#!/bin/sh\n' + body, { mode: 0o700 });
  const compare = (project = root, ms: number = Infinity) => {
    const expected = checkResolvedLeanToolchainReadiness({ projectRoot: project, env, timeoutMs: ms });
    const result = handle.exports.leanToolchainReadiness(project, env, Number.isFinite(ms) ? ms : undefined);
    expect(result).toEqual(expected);
    return result;
  };
  it('uses the frozen cwd, arguments and environment, and returns the same fingerprint', () => {
    compiler(
      '[ "$PWD" = "$CHECK_ROOT" ] && [ "$1" = "$CHECK_ARG" ] && [ -z "$HOME" ] || exit 1\necho "Lean (version 4.33.0-rc1, Release)"\necho "编译器" >&2',
    );
    expect(compare().status).toBe('ready');
    fs.writeFileSync(path.join(root, 'lean-toolchain'), 'v4.32.0');
    expect(compare().status).toBe('invalid');
    fs.writeFileSync(path.join(root, 'lean-toolchain'), 'leanprover/lean4:nightly');
    expect(compare().status).toBe('ready');
  });
  it('preserves missing tools, invalid project paths and pin file errors', () => {
    expect(compare().status).toBe('unavailable');
    fs.unlinkSync(path.join(root, 'lake'));
    expect(compare().status).toBe('unavailable');
    for (const project of ['', path.join(root, 'missing'), path.join(root, 'lean-toolchain')])
      expect(compare(project).status).toBe('invalid');
    const pin = path.join(root, 'lean-toolchain');
    fs.unlinkSync(pin);
    expect(compare().status).toBe('invalid');
    fs.symlinkSync('missing', pin);
    expect(compare().status).toBe('invalid');
    fs.unlinkSync(pin);
    fs.writeFileSync(pin, 'bad\nsecond');
    expect(compare().status).toBe('invalid');
  });
  it('limits UTF-8 diagnostics and terminates overlong or timed out probes', () => {
    compiler(`/usr/bin/printf '%s' '${'证'.repeat(1200)}' >&2\nexit 1`);
    const failure = compare();
    expect(failure.status).toBe('unavailable');
    expect(failure.diagnostics).not.toContain('�');
    compiler('/usr/bin/head -c 33000 /dev/zero | /usr/bin/tr "\\000" x; exec /bin/sleep 30');
    expect(compare().status).toBe('unavailable');
    compiler('echo waiting >&2\nexec /bin/sleep 30');
    expect(compare(root, 250).diagnostics).toMatch(/timed out after 250ms.*waiting/u);
  });
});
