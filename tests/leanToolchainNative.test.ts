import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { checkResolvedLeanToolchainReadiness } from '../src/math/leanToolchainReadiness';

describe.skipIf(process.platform !== 'linux')('process readiness for a frozen Lean toolchain', () => {
  let root: string;
  let env: NodeJS.ProcessEnv;
  beforeEach(() => {
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'lean-probe-'));
    env = { PATH: root, CHECK_ROOT: root, CHECK_ARG: '--version' };
    fs.writeFileSync(path.join(root, 'lean-toolchain'), 'leanprover/lean4:v4.33.0-rc1\n');
    fs.writeFileSync(path.join(root, 'lake'), '', { mode: 0o700 });
  });
  afterEach(() => fs.rmSync(root, { recursive: true, force: true }));
  const compiler = (body: string) => fs.writeFileSync(path.join(root, 'lean'), '#!/bin/sh\n' + body, { mode: 0o700 });
  const probe = (projectRoot = root, timeoutMs = Infinity) =>
    checkResolvedLeanToolchainReadiness({ projectRoot, env, timeoutMs });
  it('uses the frozen cwd, arguments and environment', () => {
    compiler(
      '[ "$PWD" = "$CHECK_ROOT" ] && [ "$1" = "$CHECK_ARG" ] && [ -z "$HOME" ] || exit 1\necho "Lean (version 4.33.0-rc1, Release)"\necho "编译器" >&2',
    );
    expect(probe().status).toBe('ready');
    fs.writeFileSync(path.join(root, 'lean-toolchain'), 'v4.32.0');
    expect(probe().status).toBe('invalid');
    fs.writeFileSync(path.join(root, 'lean-toolchain'), 'leanprover/lean4:nightly');
    expect(probe().status).toBe('ready');
  });
  it('preserves missing tools, invalid project paths and pin file errors', () => {
    expect(probe().status).toBe('unavailable');
    fs.unlinkSync(path.join(root, 'lake'));
    expect(probe().status).toBe('unavailable');
    for (const project of ['', path.join(root, 'missing'), path.join(root, 'lean-toolchain')])
      expect(probe(project).status).toBe('invalid');
    const pin = path.join(root, 'lean-toolchain');
    fs.unlinkSync(pin);
    expect(probe().status).toBe('invalid');
    fs.symlinkSync('missing', pin);
    expect(probe().status).toBe('invalid');
    fs.unlinkSync(pin);
    fs.writeFileSync(pin, 'bad\nsecond');
    expect(probe().status).toBe('invalid');
  });
  it('limits UTF-8 diagnostics and terminates overlong or timed out probes', () => {
    compiler(`/usr/bin/printf '%s' '${'证'.repeat(1200)}' >&2\nexit 1`);
    const failure = probe();
    expect(failure.status).toBe('unavailable');
    expect(failure.diagnostics).not.toContain('�');
    compiler('/usr/bin/head -c 33000 /dev/zero | /usr/bin/tr "\\000" x; exec /bin/sleep 30');
    expect(probe().status).toBe('unavailable');
    compiler('echo waiting >&2\nexec /bin/sleep 30');
    expect(probe(root, 250).diagnostics).toMatch(/timed out after 250ms.*waiting/u);
  });
});
