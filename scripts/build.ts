#!/usr/bin/env bun
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';
import { buildAgentTools, noDesktopRuntime } from './build-agent-tools';
import { buildMathResources } from './build-math-resources';
import {
  mathBuildAgentToolFiles,
  mathBuildFile,
  mathBuildSource,
  mathRuntimeInputPaths,
  MATH_AGENT_TOOLS_DIRECTORY,
  MATH_SOLVER_BUNDLE,
} from '../src/math/mathBuildManifest';
import { canonicalMathJson, writeMathJsonDurable } from '../src/math/mathRuntimeIo';
import { isMathPathWithin } from '../src/math/paths';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const option = (name: string): string | undefined => {
  const index = args.indexOf(name);
  if (index < 0) return undefined;
  const value = args[index + 1];
  if (!value || value.startsWith('--')) throw new Error(`Missing value for ${name}`);
  return value;
};
if (args.includes('--help') || args.includes('-h')) {
  console.log(
    'Usage: bun run build [--state-root DIRECTORY] [--native-process ABSOLUTE_LIBRARY]\nBuilds the isolated mathematics solver. On Linux, --native-process bundles the specified Rust process backend.',
  );
} else {
  const startedAt = new Date().toISOString();
  const stateRoot = path.resolve(
    option('--state-root') || path.join(root, '..', '.deepscientist-math-standalone-state'),
  );
  if (isMathPathWithin(root, stateRoot)) throw new Error('math_build_state_root_must_be_external');
  const nativePath = option('--native-process');
  if (nativePath && (process.platform !== 'linux' || !path.isAbsolute(nativePath)))
    throw new Error('math_native_process_requires_absolute_linux_path');
  const nativeBytes = nativePath ? fs.readFileSync(nativePath) : undefined;
  const nativeDigest = nativeBytes ? crypto.createHash('sha256').update(nativeBytes).digest('hex') : undefined;
  const source = mathBuildSource(root);
  const output = path.join(root, 'out');
  const bundleRoot = path.join(output, 'main');
  fs.mkdirSync(output, { recursive: true });
  const staging = fs.mkdtempSync(path.join(output, '.math-build-'));
  const candidate = path.join(staging, 'main');
  const previous = path.join(staging, 'previous');
  let preserveStaging = false;
  try {
    // Reject any reintroduced desktop dependency instead of leaving a runtime stub.
    const { metafile } = await build({
      absWorkingDir: root,
      outfile: path.join(candidate, MATH_SOLVER_BUNDLE),
      bundle: true,
      metafile: true,
      platform: 'node',
      define: {
        ...buildMathResources(root, candidate),
        ...(nativeDigest && { __THEOREMOS_NATIVE_PROCESS_SHA256__: JSON.stringify(nativeDigest) }),
      },
      loader: { '.py': 'text', '.lean': 'text' },
      tsconfig: path.join(root, 'tsconfig.json'),
      logLevel: 'silent',
      plugins: [noDesktopRuntime],
      entryPoints: ['scripts/mathematics/runMathProof.ts'],
      format: 'cjs',
    });
    const agentToolsDirectory = path.join(candidate, MATH_AGENT_TOOLS_DIRECTORY);
    const toolMetafile = await buildAgentTools(root, agentToolsDirectory, { addon: nativeBytes });
    if (nativeBytes) {
      fs.writeFileSync(path.join(candidate, 'theoremos-process.node'), nativeBytes, { flag: 'wx', mode: 0o444 });
      fs.writeFileSync(path.join(candidate, 'theoremos-process.sha256'), nativeDigest + '\n', {
        flag: 'wx',
        mode: 0o444,
      });
    }
    const knownInputs = new Set(source.inputs.map(entry => entry.path));
    const bundledPaths = [...Object.keys(metafile.inputs), ...Object.keys(toolMetafile.inputs)]
      .filter(file => file !== '<define:__THEOREMOS_RESOURCE_DIGESTS__>')
      .map(file => path.resolve(root, file.replace(/\?raw$/u, '')))
      // The solver can run without installed dependencies. Package metadata and output hashes pin the bundled bytes.
      .filter(file => !file.split(path.sep).includes('node_modules'))
      .map(file => path.relative(root, file));
    const runtimeInputs = mathRuntimeInputPaths(root, [...bundledPaths, 'scripts/build-agent-tools.ts']);
    const unknownInput = runtimeInputs.find(relative => !knownInputs.has(path.join(root, relative)));
    if (unknownInput) throw new Error('math_runtime_build_input_unknown:' + unknownInput);
    if (canonicalMathJson(mathBuildSource(root)) !== canonicalMathJson(source))
      throw new Error('math_runtime_build_inputs_changed');
    const bundles = [
      {
        ...mathBuildFile(path.join(candidate, MATH_SOLVER_BUNDLE)),
        path: path.join(bundleRoot, MATH_SOLVER_BUNDLE),
      },
    ];
    const agentTools = mathBuildAgentToolFiles(agentToolsDirectory).map(entry => ({
      ...entry,
      path: path.join(bundleRoot, path.relative(candidate, entry.path)),
    }));
    const buildId = crypto.randomUUID();
    const builds = path.join(stateRoot, 'builds');
    const directory = path.join(builds, buildId);
    fs.mkdirSync(builds, { recursive: true, mode: 0o700 });
    fs.mkdirSync(directory, { mode: 0o700 });
    const manifest = path.join(directory, 'manifest.json');
    try {
      writeMathJsonDurable(
        manifest,
        {
          schema: 'deepscientist.math.build-manifest.v4',
          buildId,
          startedAt,
          finishedAt: new Date().toISOString(),
          source,
          runtimeInputs,
          bundleRoot,
          bundles,
          agentTools,
        },
        0o400,
      );
      const hasPrevious = fs.existsSync(bundleRoot);
      if (hasPrevious) fs.renameSync(bundleRoot, previous);
      try {
        fs.renameSync(candidate, bundleRoot);
      } catch (error) {
        if (hasPrevious) {
          // If restoration itself fails, leave the prior bundle available in staging.
          preserveStaging = true;
          fs.renameSync(previous, bundleRoot);
          preserveStaging = false;
        }
        throw error;
      }
    } catch (error) {
      fs.rmSync(directory, { recursive: true, force: true });
      throw error;
    }
    console.log(JSON.stringify({ buildId, buildManifestRef: manifest, bundleRoot, bundleCount: bundles.length }));
  } finally {
    if (!preserveStaging) fs.rmSync(staging, { recursive: true, force: true });
  }
}
