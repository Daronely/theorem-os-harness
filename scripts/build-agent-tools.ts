#!/usr/bin/env bun
import fs from 'node:fs';
import crypto from 'node:crypto';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { parseArgs } from 'node:util';
import { build, type Metafile, type Plugin } from 'esbuild';
import { agentToolCommands } from '../bin/math';
import { buildMathResources } from './build-math-resources';

export const noDesktopRuntime: Plugin = {
  name: 'no-desktop-runtime',
  setup(build) {
    build.onResolve({ filter: /^(?:electron|react|react-dom|@office-ai\/platform)(?:\/|$)/ }, ({ path }) => {
      throw new Error(`Desktop dependency is forbidden: ${path}`);
    });
  },
};

/** Build the dispatcher and its commands in a fresh output directory. */
export async function buildAgentTools(
  root: string,
  output: string,
  options: { native?: string; addon?: Buffer | string } = {},
): Promise<Metafile> {
  const { native } = options;
  const migrated = new Set(native ? execFileSync(native, ['--list'], { encoding: 'utf8' }).trim().split('\n') : []);
  // Historical Rust dispatchers still advertise this host scheduling command.
  migrated.delete('plan-validate');
  const hosted = Object.keys(agentToolCommands).some(name => !migrated.has(name));
  for (const name of migrated)
    if (!Object.hasOwn(agentToolCommands, name)) throw new Error(`Unknown native worker command: ${name}`);
  const addon = hosted
    ? typeof options.addon === 'string'
      ? fs.readFileSync(options.addon)
      : options.addon
    : undefined;
  const { metafile } = await build({
    absWorkingDir: root,
    entryPoints: {
      math: 'scripts/mathematics/agentTools.ts',
      // The source CLI and the bundle share the command registry in bin/math.ts.
      ...Object.fromEntries(Object.entries(agentToolCommands).filter(([name]) => !migrated.has(name))),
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
    plugins: [noDesktopRuntime],
  });
  // Nothing may stay a runtime import: the shell sees no node_modules.
  const external = Object.values(metafile.outputs).flatMap(item =>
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
  return metafile;
}

if (import.meta.main) {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const { values } = parseArgs({
    options: { out: { type: 'string' }, 'rust-tools': { type: 'string' }, 'native-process': { type: 'string' } },
  });
  if (values.out === '') throw new Error('Missing value for --out');
  const output = path.resolve(values.out ?? path.join(root, 'out/agent-tools'));
  const existing = fs.lstatSync(output, { throwIfNoEntry: false });
  if (existing && (!existing.isDirectory() || fs.readdirSync(output).length > 0))
    throw new Error(`Agent tools output must be an empty directory: ${output}`);

  const native = values['rust-tools'] ? path.resolve(values['rust-tools']) : undefined;
  const addon = values['native-process'] ? path.resolve(values['native-process']) : undefined;
  const parent = path.dirname(output);
  fs.mkdirSync(parent, { recursive: true });
  const staging = fs.mkdtempSync(path.join(parent, '.agent-tools-'));
  try {
    const candidate = path.join(staging, 'tools');
    await buildAgentTools(root, candidate, { native, addon });
    const files = fs
      .readdirSync(candidate, { withFileTypes: true })
      .filter(entry => !entry.isDirectory())
      .map(entry => entry.name)
      .sort();
    fs.renameSync(candidate, output);
    console.log(JSON.stringify({ output, files }));
  } finally {
    fs.rmSync(staging, { recursive: true, force: true });
  }
}
