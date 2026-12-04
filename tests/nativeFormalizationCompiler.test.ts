import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { elaborateFormalization } from '../src/solver/formalizationElaboration';
import { getLeanTaskEnvironment } from '../src/math/leanTaskEnvironment';
import { leanStatementContextCommands } from '../src/math/leanStatementContext';
import { mathDigest, canonicalMathJson } from '../src/math/mathRuntimeIo';

vi.mock('../src/math/nativeProcess', async original => {
  const addon = process.env.THEOREMOS_TEST_PROCESS_ADDON;
  if (!addon) return original();
  const handle = { exports: {} };
  process.dlopen(handle, addon);
  return { nativeProcess: handle.exports };
});

const bin = path.join(
  os.homedir(),
  '.elan/toolchains',
  getLeanTaskEnvironment('standard').toolchain.replaceAll('/', '--').replace(':', '---'),
  'bin',
);
const enabled = process.env.THEOREMOS_TEST_PROCESS_ADDON && fs.existsSync(path.join(bin, 'lean'));
describe.skipIf(!enabled)('sandboxed native formalization compiler', () => {
  let directory: string;
  afterEach(() => {
    if (directory) fs.rmSync(directory, { recursive: true, force: true });
  });
  const setup = () => {
    directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'native-authoring-compiler-')));
    const env = {
      PATH: bin + ':/usr/bin:/bin',
      HOME: os.homedir(),
      ELAN_HOME: path.join(os.homedir(), '.elan'),
      DEEPSCIENTIST_MATH_ENV_FILE: path.join(directory, 'test.env'),
    };
    fs.writeFileSync(env.DEEPSCIENTIST_MATH_ENV_FILE, '');
    return { env, timeoutMs: 60_000, structureContext: true, boundedLibraryContext: true };
  };
  it('compiles an erased declaration and authenticates the real bounded kernel export', async () => {
    const options = setup();
    const output = await elaborateFormalization(
      path.join(directory, 'attempt'),
      'theorem local_identity (n : Nat) : n = n := by rfl\n',
      'standard',
      options,
    );
    const source =
      'import Lean\nimport Formalization\n' +
      leanStatementContextCommands(
        [{ id: 'local_identity', name: 'local_identity' }],
        [{ module: 'Formalization', file: 'Formalization.lean' }],
        '.lake/formalization-context.json',
        options,
      ) +
      '\n';
    expect(fs.readFileSync(path.join(directory, 'attempt/project/FormalizationContext.lean'), 'utf8')).toBe(source);
    expect(output.snapshot).toMatchObject({
      targets: [{ name: 'local_identity', context: { bindings: {}, semantic: {}, structures: {} } }],
    });
    expect(output.snapshotDigest).toBe(mathDigest(canonicalMathJson(output.snapshot)));
    expect(output.compilation.diagnostics).toMatchObject({
      exitCode: 0,
      timedOut: false,
      artifactRecords: expect.any(Array),
    });
  }, 90_000);
  it('cancels the native compiler and writes a failure record', async () => {
    const options = setup(),
      controller = new AbortController();
    const attempt = path.join(directory, 'cancelled');
    const work = elaborateFormalization(attempt, 'theorem local_cancel : True := by trivial\n', 'standard', {
      ...options,
      signal: controller.signal,
    });
    controller.abort();
    await expect(work).rejects.toThrow(/abort|formalization_elaboration_failed/iu);
    expect(fs.existsSync(path.join(attempt, 'failure.json'))).toBe(true);
    expect(fs.existsSync(path.join(attempt, 'elaboration.json'))).toBe(false);
  });
  it('retains a compiler error and publishes no elaboration for an ill-typed candidate', async () => {
    const options = setup();
    const attempt = path.join(directory, 'attempt');
    await expect(
      elaborateFormalization(attempt, 'theorem local_bad : Nat = true := by sorry\n', 'standard', options),
    ).rejects.toThrow('formalization_elaboration_failed');
    const diagnostics = JSON.parse(fs.readFileSync(path.join(attempt, 'diagnostics.json'), 'utf8'));
    expect(diagnostics.firstBlocking).toMatchObject({ severity: 'error' });
    expect(fs.existsSync(path.join(attempt, 'elaboration.json'))).toBe(false);
  }, 90_000);
});
