import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { parse as parseToml } from 'smol-toml';
import { mathDigest, canonicalMathJson, mathFileIdentity, readMathFile } from '../math/mathRuntimeIo';
import { assertMathCanonicalPath } from '../math/paths';
import type { AgentHarnessIdentity } from '../math/agentHarnessIdentity';

export type ResearchHarnessIdentity = AgentHarnessIdentity;

const executableDigests = new Map<string, { stamp: string; digest: string }>();

function executableDigest(file: string): string {
  const fd = fs.openSync(file, 'r');
  try {
    const start = fs.fstatSync(fd, { bigint: true });
    if (!start.isFile()) throw new Error('math_harness_identity_changed');
    // Match both the inode and change time so replacement and same-size rewrites invalidate the digest.
    const stamp = mathFileIdentity(start);
    const cached = executableDigests.get(file);
    if (cached?.stamp === stamp) return cached.digest;
    const hash = createHash('sha256');
    const buffer = Buffer.allocUnsafe(1024 * 1024);
    let bytes: number;
    while ((bytes = fs.readSync(fd, buffer, 0, buffer.length, null)) > 0) hash.update(buffer.subarray(0, bytes));
    if (
      mathFileIdentity(fs.fstatSync(fd, { bigint: true })) !== stamp ||
      mathFileIdentity(fs.statSync(file, { bigint: true })) !== stamp
    )
      throw new Error('math_harness_identity_changed');
    const digest = hash.digest('hex');
    executableDigests.set(file, { stamp, digest });
    return digest;
  } finally {
    fs.closeSync(fd);
  }
}

export function requireCodexHarness(id: string): void {
  if (id !== 'codex')
    throw new Error(
      'math_harness_retired: only Codex is supported. Use the original harness revision to resume a historical run.',
    );
}

function locateExecutable(command: string, searchPath: string): string | undefined {
  const candidates = path.isAbsolute(command)
    ? [command]
    : command.includes(path.sep)
      ? [path.resolve(command)]
      : searchPath
          .split(path.delimiter)
          .filter(directory => path.isAbsolute(directory))
          .map(directory => path.join(directory, command));
  return candidates.find(file => {
    try {
      fs.accessSync(file, fs.constants.X_OK);
      return fs.statSync(file).isFile();
    } catch {
      return false;
    }
  });
}

/** Freeze the Codex executable, config.toml, and any catalog it declares. */
export function bindResearchHarness(
  id: string,
  command: string,
  profile: string,
  environment: NodeJS.ProcessEnv = process.env,
): ResearchHarnessIdentity {
  requireCodexHarness(id);
  const executable = locateExecutable(command, environment.PATH ?? '');
  if (!executable) throw new Error('math_harness_executable_unavailable:codex');
  const binary = fs.realpathSync(executable);
  assertMathCanonicalPath(profile);
  if (!fs.statSync(profile).isDirectory()) throw new Error('math_harness_profile_invalid');
  const file = path.join(profile, 'config.toml');
  assertMathCanonicalPath(file);
  const config = fs.existsSync(file) ? fs.readFileSync(file) : undefined;
  const configuration = [{ name: 'config.toml', sha256: config ? mathDigest(config) : null }];
  const catalog = config && parseToml(config.toString('utf8')).model_catalog_json;
  // Profiles without a declaration retain the digest stored by earlier runtimes.
  if (typeof catalog === 'string') {
    const catalogFile = path.resolve(profile, catalog);
    assertMathCanonicalPath(catalogFile);
    configuration.push({ name: 'model_catalog_json', sha256: mathDigest(readMathFile(catalogFile).bytes) });
  }
  return {
    id: 'codex',
    executable: binary,
    executableDigest: executableDigest(binary),
    profile,
    configurationDigest: mathDigest(canonicalMathJson({ configuration, endpoints: {} })),
  };
}

export function assertResearchHarnessCurrent(
  identity: ResearchHarnessIdentity,
  environment: NodeJS.ProcessEnv = process.env,
): void {
  const current = bindResearchHarness(identity.id, identity.executable, identity.profile, environment);
  if (canonicalMathJson(identity) !== canonicalMathJson(current)) throw new Error('math_harness_identity_changed');
}
