#!/usr/bin/env bun
import fs from 'node:fs';
import crypto from 'node:crypto';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { parseArgs } from 'node:util';
import { build } from 'esbuild';
import { buildMathResources } from './build-math-resources';

/**
 * The commands an Agent's shell runs, bundled into one directory outside the application: the web worker hides
 * the application tree from Agent shells, so these files are all of the code a shell can read. `--out DIR`.
 */
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { values } = parseArgs({
  options: { out: { type: 'string' }, 'rust-tools': { type: 'string' }, 'native-process': { type: 'string' } },
});
const output = path.resolve(values.out ?? path.join(root, 'out/agent-tools'));
const agentToolCommands = {
  'check-lean': 'checkLean.ts',
  'search-lean': 'searchLean.ts',
  knowledge: 'theoremKnowledge.ts',
  library: 'library.ts',
  declarations: 'readDeclarations.ts',
  hub: 'huggingMath.ts',
  checkpoint: 'checkpoint.ts',
  'plan-validate': 'planValidate.ts',
  'check-finite': 'checkFinite.ts',
  'kernel-certificate': 'kernelCertificate.ts',
  continuation: 'readContinuation.ts',
} as const;
const native = values['rust-tools'] ? path.resolve(values['rust-tools']) : undefined;
const migrated = new Set(native ? execFileSync(native, ['--list'], { encoding: 'utf8' }).trim().split('\n') : []);
const hosted = Object.keys(agentToolCommands).some(name => !migrated.has(name));
const addon = hosted && values['native-process'] ? fs.readFileSync(path.resolve(values['native-process'])) : undefined;
for (const name of migrated)
  if (!Object.hasOwn(agentToolCommands, name)) throw new Error(`Unknown native worker command: ${name}`);
fs.rmSync(output, { recursive: true, force: true });
const result = await build({
  entryPoints: {
    math: path.join(root, 'scripts/mathematics/agentTools.ts'),
    ...Object.fromEntries(
      Object.entries(agentToolCommands)
        .filter(([name]) => !migrated.has(name))
        .map(([name, file]) => [name, path.join(root, 'scripts/mathematics', file)]),
    ),
  },
  // ESM for the commands' top-level await; bundled CommonJS dependencies still need require for node: modules.
  outdir: output,
  outExtension: { '.js': '.mjs' },
  bundle: true,
  platform: 'node',
  format: 'esm',
  define: {
    ...buildMathResources(root, output),
    ...(addon && {
      __THEOREMOS_NATIVE_PROCESS_SHA256__: JSON.stringify(crypto.createHash('sha256').update(addon).digest('hex')),
    }),
  },
  minify: true,
  legalComments: 'none',
  metafile: true,
  banner: {
    js: "import{createRequire as __agentRequire}from'node:module';const require=__agentRequire(import.meta.url);const __dirname=import.meta.dirname;",
  },
  loader: { '.py': 'text', '.lean': 'text' },
  tsconfig: path.join(root, 'tsconfig.json'),
  logLevel: 'silent',
});
// Nothing may stay a runtime import: the shell sees no node_modules.
const external = Object.values(result.metafile.outputs).flatMap(item =>
  item.imports.filter(entry => entry.external && !entry.path.startsWith('node:')),
);
if (external.length)
  throw new Error(
    `Agent tools import outside the bundle: ${[...new Set(external.map(entry => entry.path))].join(', ')}`,
  );
if (addon) fs.writeFileSync(path.join(output, 'theoremos-process.node'), addon, { flag: 'wx', mode: 0o444 });
if (native) {
  const dispatcher = path.join(output, 'math.native');
  // Legacy tools in this bundle use the same Bun as its builder, even with a different shell PATH.
  if (hosted) fs.symlinkSync(process.execPath, path.join(output, 'bun'));
  fs.copyFileSync(native, dispatcher);
  fs.chmodSync(dispatcher, 0o755);
  for (const name of migrated) fs.linkSync(dispatcher, path.join(output, name + '.native'));
}
console.log(
  JSON.stringify({
    output,
    files: fs
      .readdirSync(output, { withFileTypes: true })
      .filter(entry => !entry.isDirectory())
      .map(entry => entry.name)
      .sort(),
  }),
);
