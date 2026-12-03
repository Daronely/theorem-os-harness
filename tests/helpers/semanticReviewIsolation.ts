import fs from 'node:fs';
import path from 'node:path';
import { getLeanTaskEnvironment } from '../../src/math/leanTaskEnvironment';
import { mathDigest } from '../../src/math/mathRuntimeIo';
import type { MathAgentOptions } from '../../src/runtime/agentSession';

export function syntheticReviewIsolation(options: MathAgentOptions) {
  const environment = options.readIsolation!.environment;
  const config = getLeanTaskEnvironment(environment);
  const inputFile = path.join(options.workspace, 'INPUT.json');
  return {
    schema: 'theorem-os.formalization-sandbox.v2',
    backend: 'bwrap',
    workspace: '/workspace',
    profile: '/profile',
    providerId: 'sub2api',
    namespaces: ['user', 'mount', 'pid', 'ipc', 'uts', 'net'],
    network: 'role-model-relay-only',
    credentials: 'host-only',
    input: 'read-only',
    canary: 'passed',
    toolchain: config.toolchain,
    environmentDigest: config.dependencyDigest,
    inputSha256: mathDigest(fs.readFileSync(inputFile)),
    roleInstructionsSha256: mathDigest(fs.readFileSync(path.join(options.workspace, 'ROLE.md'))),
    outputSchemaSha256: mathDigest(fs.readFileSync(path.join(options.workspace, 'OUTPUT.schema.json'))),
    executableSha256: '1'.repeat(64),
    profileDigest: '2'.repeat(64),
    packages:
      environment === 'standard'
        ? { kind: 'none' }
        : { kind: 'sealed', root: '/opt/lean-packages', identity: 'synthetic-package-identity' },
  };
}
