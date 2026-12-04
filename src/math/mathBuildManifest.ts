import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { assertMathCanonicalPath, isMathPathWithin } from './paths';
import { mathDigest, mathFileIdentity, parseMathJson, readMathFile, readMathJson } from './mathRuntimeIo';
import { MATH_RUNTIME_RESOURCES } from './mathRuntimeResources';

const hash = z.string().regex(/^[a-f0-9]{64}$/u);
const fileSchema = z.object({ path: z.string(), bytes: z.number().int().nonnegative(), sha256: hash }).strict();
type MathBuildFile = z.infer<typeof fileSchema>;
const sourceSchema = z
  .object({
    root: z.string(),
    commit: z.string().regex(/^[a-f0-9]{40,64}$/u),
    submodules: z.array(z.object({ path: z.string(), commit: z.string() }).strict()),
    inputs: z.array(fileSchema),
  })
  .strict();
export const MATH_SOLVER_BUNDLE = 'math-solver.js';
/** Standalone bundles recorded by v1 through v3. */
export const MATH_RUNTIME_BUNDLES = [MATH_SOLVER_BUNDLE, 'search-lean.js', 'check-lean.js'] as const;
export const MATH_AGENT_TOOLS_DIRECTORY = 'agent-tools';
const v1Schema = z
  .object({
    schema: z.literal('deepscientist.math.build-manifest.v1'),
    buildId: z.string().uuid(),
    startedAt: z.string().datetime(),
    finishedAt: z.string().datetime(),
    source: sourceSchema,
    bundleRoot: z.string(),
    bundles: z.array(fileSchema).length(MATH_RUNTIME_BUNDLES.length),
  })
  .strict();
const schema = z.discriminatedUnion('schema', [
  v1Schema,
  v1Schema.extend({
    schema: z.literal('deepscientist.math.build-manifest.v2'),
    runtimeInputs: z.array(z.string()).nonempty(),
  }),
  v1Schema.extend({
    schema: z.literal('deepscientist.math.build-manifest.v3'),
    runtimeInputs: z.array(z.string()).nonempty(),
    agentTools: z.array(fileSchema).nonempty(),
  }),
  v1Schema.extend({
    schema: z.literal('deepscientist.math.build-manifest.v4'),
    bundles: z.array(fileSchema).length(1),
    runtimeInputs: z.array(z.string()).nonempty(),
    agentTools: z.array(fileSchema).nonempty(),
  }),
]);
export type MathBuildManifest = Readonly<z.infer<typeof schema>>;
export const MATH_BUILD_INPUTS = [
  'bun.lock',
  'package.json',
  'tsconfig.json',
  'extraction.json',
  'scripts/build.ts',
  'bin/math.ts',
  'scripts/mathematics/searchLean.ts',
] as const;
const sourceDirectories = ['src', 'scripts', 'bin', 'resources', 'skills'];
const runtimeDirectories = ['skills/theoremos-research'];
const runtimeResources = MATH_RUNTIME_RESOURCES.map(name => path.join('resources', name));
const runtimeInputs = [...MATH_BUILD_INPUTS, 'scripts/build-math-resources.ts', ...runtimeResources];
const checkedFiles = new Map<string, { identity: string; value: MathBuildFile }>();

export function mathBuildFile(file: string): MathBuildFile {
  assertMathCanonicalPath(file);
  const fd = fs.openSync(file, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW);
  try {
    const stat = fs.fstatSync(fd, { bigint: true });
    if (!stat.isFile() || stat.nlink !== BigInt(1)) throw new Error('math_build_file_invalid');
    const identity = mathFileIdentity(stat),
      previous = checkedFiles.get(file);
    if (previous?.identity === identity && mathFileIdentity(fs.lstatSync(file, { bigint: true })) === identity)
      return { ...previous.value };
    const digest = crypto.createHash('sha256');
    const buffer = Buffer.alloc(64 * 1024);
    let bytes = 0;
    for (;;) {
      const count = fs.readSync(fd, buffer, 0, buffer.length, bytes);
      if (!count) break;
      digest.update(buffer.subarray(0, count));
      bytes += count;
    }
    const after = fs.fstatSync(fd, { bigint: true });
    const named = fs.lstatSync(file, { bigint: true });
    if (identity !== mathFileIdentity(after) || identity !== mathFileIdentity(named) || after.nlink !== BigInt(1))
      throw new Error('math_build_file_changed');
    const value = { path: file, bytes, sha256: digest.digest('hex') };
    if (checkedFiles.size >= 1024) checkedFiles.delete(checkedFiles.keys().next().value!);
    checkedFiles.set(file, { identity, value });
    return { ...value };
  } finally {
    fs.closeSync(fd);
  }
}

export function mathBuildSource(
  root: string,
  inputPaths: readonly string[] = MATH_BUILD_INPUTS,
): z.infer<typeof sourceSchema> {
  assertMathCanonicalPath(root);
  return {
    root,
    commit: mathBuildCommit(root),
    submodules: [],
    inputs: mathBuildInputs(root, inputPaths, sourceDirectories),
  };
}

function mathBuildCommit(root: string): string {
  const provenance = z
    .object({
      schema: z.literal('deepscientist.math.extraction.v1'),
      sourceCommit: z.string().regex(/^[a-f0-9]{40,64}$/u),
    })
    .parse(readMathJson(path.join(root, 'extraction.json')));
  return provenance.sourceCommit;
}

const browserFixtureDirectory = path.join('scripts', 'e2e');

function mathBuildInputPaths(
  root: string,
  inputPaths: readonly string[],
  directories: readonly string[],
  includeBrowserFixtures = false,
): string[] {
  const paths = new Set(inputPaths);
  const collect = (directory: string): void => {
    const absolute = path.join(root, directory);
    assertMathCanonicalPath(absolute);
    for (const entry of fs.readdirSync(absolute, { withFileTypes: true })) {
      const relative = path.join(directory, entry.name);
      if (!includeBrowserFixtures && relative === browserFixtureDirectory) continue;
      if (entry.isSymbolicLink()) throw new Error('math_build_source_symlink');
      if (entry.isDirectory()) collect(relative);
      else if (entry.isFile()) paths.add(relative);
      else throw new Error('math_build_source_invalid');
    }
  };
  for (const directory of directories) if (fs.existsSync(path.join(root, directory))) collect(directory);
  return [...paths].sort();
}

export function mathRuntimeInputPaths(root: string, bundledPaths: readonly string[]): string[] {
  return mathBuildInputPaths(root, [...runtimeInputs, ...bundledPaths], runtimeDirectories);
}

function mathBuildInputs(
  root: string,
  inputPaths: readonly string[],
  directories: readonly string[],
  includeBrowserFixtures = false,
): MathBuildFile[] {
  return mathBuildInputPaths(root, inputPaths, directories, includeBrowserFixtures).map(relative => {
    const file = path.resolve(root, relative);
    if (!isMathPathWithin(root, file) || file === root) throw new Error('math_build_input_invalid');
    return mathBuildFile(file);
  });
}

function sameBuildBytes(expected: MathBuildFile | undefined, actual: MathBuildFile): boolean {
  return expected?.bytes === actual.bytes && expected.sha256 === actual.sha256;
}

function sameBuildFile(expected: MathBuildFile | undefined, actual: MathBuildFile): boolean {
  return expected?.path === actual.path && sameBuildBytes(expected, actual);
}

export function mathBuildAgentToolFiles(directory: string): MathBuildFile[] {
  return mathBuildInputs(directory, [], ['.']);
}

/** Check the packaged tools or their identical copy outside the Web worker's hidden application root. */
export function assertMathBuildAgentTools(
  manifest: MathBuildManifest,
  directory = path.join(manifest.bundleRoot, MATH_AGENT_TOOLS_DIRECTORY),
): void {
  if (!('agentTools' in manifest)) return;
  const packaged = path.join(manifest.bundleRoot, MATH_AGENT_TOOLS_DIRECTORY);
  const actual = mathBuildAgentToolFiles(directory);
  if (
    actual.length !== manifest.agentTools.length ||
    !actual.some(entry => entry.path === path.join(directory, 'math.mjs')) ||
    actual.some((entry, index) => {
      const relative = path.relative(directory, entry.path);
      return !sameBuildFile(manifest.agentTools[index], { ...entry, path: path.join(packaged, relative) });
    })
  )
    throw new Error('math_build_artifact_changed');
}

export function readMathBuildManifest(
  file: string,
  root: string,
  bundleRoot: string,
  scope: 'runtime' | 'source' = 'source',
): MathBuildManifest {
  return verifyMathBuildManifest(file, root, bundleRoot, scope).manifest;
}

/** Hash the same manifest bytes used for the source and artifact checks. */
export function readMathBuildManifestDigest(
  file: string,
  root: string,
  bundleRoot: string,
  expectedDigest?: string,
  scope: 'runtime' | 'source' = 'runtime',
  options: {
    encoding?: 'utf8';
    maxBytes?: number;
    expectedTextDigest?: { digest: string; mismatch: string };
  } = {},
): string {
  const { bytes } = verifyMathBuildManifest(file, root, bundleRoot, scope, options.maxBytes);
  // Workflow requests historically hashed the decoded text, which omits a UTF-8 BOM.
  const textDigest =
    options.encoding === 'utf8' || options.expectedTextDigest
      ? mathDigest(new TextDecoder('utf-8').decode(bytes))
      : undefined;
  if (options.expectedTextDigest && textDigest !== options.expectedTextDigest.digest)
    throw new Error(options.expectedTextDigest.mismatch);
  const digest = options.encoding === 'utf8' ? textDigest! : mathDigest(bytes);
  if (expectedDigest !== undefined && expectedDigest !== digest) throw new Error('math_build_manifest_changed');
  return digest;
}

function verifyMathBuildManifest(
  file: string,
  root: string,
  bundleRoot: string,
  scope: 'runtime' | 'source',
  maxBytes?: number,
) {
  assertMathCanonicalPath(file);
  const stat = fs.lstatSync(file, { bigint: true });
  if ((stat.mode & 0o222n) !== 0n) throw new Error('math_build_manifest_not_frozen');
  const { bytes, identity } = readMathFile(file, maxBytes);
  if (identity !== mathFileIdentity(stat)) throw new Error('math_build_manifest_changed');
  const parsed = schema.safeParse(parseMathJson(bytes, 'math_build_manifest_invalid'));
  if (!parsed.success) throw new Error('math_build_manifest_invalid');
  const manifest = parsed.data;
  const bundleNames =
    manifest.schema === 'deepscientist.math.build-manifest.v4' ? [MATH_SOLVER_BUNDLE] : MATH_RUNTIME_BUNDLES;
  if (
    manifest.source.root !== root ||
    manifest.bundleRoot !== bundleRoot ||
    bundleNames.some(name => !manifest.bundles.some(item => item.path === path.join(bundleRoot, name)))
  )
    throw new Error('math_build_manifest_identity');
  const expected = manifest.source;
  if (expected.commit !== mathBuildCommit(root) || expected.submodules.length !== 0)
    throw new Error('math_build_source_changed');
  if (scope === 'source' || manifest.schema === 'deepscientist.math.build-manifest.v1') {
    // v1 builds originally scanned the browser fixtures alongside runtime source.
    const includeBrowserFixtures =
      manifest.schema === 'deepscientist.math.build-manifest.v1' &&
      expected.inputs.some(entry => entry.path.startsWith(path.join(root, browserFixtureDirectory) + path.sep));
    const inputs = mathBuildInputs(root, MATH_BUILD_INPUTS, sourceDirectories, includeBrowserFixtures);
    if (
      expected.inputs.length !== inputs.length ||
      inputs.some((entry, index) => !sameBuildFile(expected.inputs[index], entry))
    )
      throw new Error('math_build_source_changed');
  } else {
    const paths = mathRuntimeInputPaths(root, manifest.runtimeInputs);
    const frozen = new Map(expected.inputs.map(entry => [entry.path, entry]));
    if (
      paths.length !== manifest.runtimeInputs.length ||
      paths.some((relative, index) => {
        if (relative !== manifest.runtimeInputs[index]) return true;
        const sourceFile = path.join(root, relative);
        if (!isMathPathWithin(root, sourceFile) || !frozen.has(sourceFile) || !fs.existsSync(sourceFile)) return true;
        return !sameBuildFile(frozen.get(sourceFile), mathBuildFile(sourceFile));
      })
    )
      throw new Error('math_build_source_changed');
  }
  for (const entry of manifest.bundles)
    if (!sameBuildFile(entry, mathBuildFile(entry.path))) throw new Error('math_build_artifact_changed');
  if (manifest.schema !== 'deepscientist.math.build-manifest.v1') {
    for (const relative of runtimeResources) {
      const built = path.join(bundleRoot, relative);
      if (
        !fs.existsSync(built) ||
        !sameBuildBytes(
          expected.inputs.find(entry => entry.path === path.join(root, relative)),
          mathBuildFile(built),
        )
      )
        throw new Error('math_build_artifact_changed');
    }
  }
  assertMathBuildAgentTools(manifest);
  if (manifest.schema === 'deepscientist.math.build-manifest.v4') {
    // Native v4 builds package identical addons beside the solver and the agent tools.
    const name = 'theoremos-process.node';
    const addon = manifest.agentTools.find(
      entry => entry.path === path.join(bundleRoot, MATH_AGENT_TOOLS_DIRECTORY, name),
    );
    const solverAddon = path.join(bundleRoot, name);
    if (
      addon &&
      (!fs.existsSync(solverAddon) ||
        (fs.lstatSync(solverAddon).mode & 0o222) !== 0 ||
        !sameBuildBytes(addon, mathBuildFile(solverAddon)))
    )
      throw new Error('math_build_artifact_changed');
  }
  return { manifest, bytes };
}
