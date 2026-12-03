import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const addon = fs.readFileSync(path.join(root, 'target/release/libtheoremos_process.so'));
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-native-archive-'));
try {
  fs.writeFileSync(path.join(tmp, 'theoremos-process.node'), addon, { mode: 0o444 });
  for (const backend of ['legacy', 'native']) {
    await build({
      stdin: {
        resolveDir: root,
        contents:
          "export { readSolverRunState, writeSolverRunState } from './src/solver/archive';" +
          "export { nativeProcess } from './src/math/nativeProcess';",
      },
      bundle: true,
      platform: 'node',
      format: 'cjs',
      outfile: path.join(tmp, backend + '.cjs'),
      define:
        backend === 'native'
          ? { __THEOREMOS_NATIVE_PROCESS_SHA256__: JSON.stringify(createHash('sha256').update(addon).digest('hex')) }
          : {},
    });
  }
  for (const runtime of ['node', 'bun']) {
    const cwd = path.join(tmp, runtime);
    fs.mkdirSync(cwd);
    const result = spawnSync(runtime, [path.join(root, 'tests/helpers/nativeArchiveParity.cjs'), tmp], {
      cwd,
      encoding: 'utf8',
      timeout: 15_000,
    });
    assert.equal(result.status, 0, result.error?.message ?? result.stderr);
    console.log(`Run archive compatibility passed under ${runtime}`);
  }
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
