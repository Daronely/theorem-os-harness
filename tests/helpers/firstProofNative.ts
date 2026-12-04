import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { MATH_BUILD_INPUTS } from '../../src/math/mathBuildManifest';

const checkout = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const firstProofBinary = process.env.THEOREMOS_TEST_BINARY;
let isolated: string | undefined, build: string | undefined;
export function closeFirstProofFixture() {
  if (isolated) fs.rmSync(isolated, { recursive: true, force: true });
}
function isolatedCheckout() {
  if (!isolated) {
    isolated = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'first-proof-native-')));
    const root = path.join(isolated, 'source');
    for (const name of new Set([
      ...MATH_BUILD_INPUTS,
      'src',
      'scripts',
      'bin',
      'resources',
      'skills',
      'examples/first-proof/batch3',
    ])) {
      fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
      fs.cpSync(path.join(checkout, name), path.join(root, name), { recursive: true });
    }
    fs.symlinkSync(path.join(checkout, 'node_modules'), path.join(root, 'node_modules'));
  }
  return path.join(isolated, 'source');
}
export function nativeBuildManifest() {
  if (!build) {
    const root = isolatedCheckout();
    const run = spawnSync(firstProofBinary!, ['build', '--root', root, '--state-root', path.join(isolated!, 'state')], {
      encoding: 'utf8',
    });
    if (run.status !== 0) throw new Error(run.stderr || run.error?.message);
    build = JSON.parse(run.stdout).buildManifestRef as string;
  }
  return build;
}
export function nativeFirstProof(args: string[]) {
  const root = isolatedCheckout();
  const result = spawnSync(firstProofBinary!, ['__package', path.join(root, 'bin/math.ts'), 'first-proof', ...args], {
    cwd: root,
    encoding: 'utf8',
    maxBuffer: 16 << 20,
    env: {
      ...process.env,
      ...(['import', 'check'].includes(args[args.indexOf('--phase') + 1]!) ? { PATH: '' } : {}),
      THEOREMOS_LIBRARY_HOST_CONFIG: undefined,
    },
  });
  if (result.status !== 0 && result.status !== 2) throw new Error(result.stderr || result.error?.message);
  return { code: result.status, report: JSON.parse(result.stdout) };
}
