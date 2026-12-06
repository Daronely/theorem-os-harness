import fs from 'node:fs';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import { assertResearchHarnessCurrent, bindResearchHarness } from '../src/runtime/researchHarness';
import { temporaryDirectory } from './helpers/files';

describe('research harness configuration identity', () => {
  let profile: string;
  let executable: string;
  let configFile: string;
  let catalogFile: string;
  const bind = () => bindResearchHarness('codex', executable, profile);

  beforeEach(() => {
    profile = temporaryDirectory('research-harness-');
    executable = path.join(profile, 'codex');
    fs.writeFileSync(executable, '#!/bin/sh\nexit 0\n', { mode: 0o700 });
    configFile = path.join(profile, 'config.toml');
    catalogFile = path.join(profile, 'models.json');
  });
  afterEach(() => {
    fs.rmSync(profile, { recursive: true, force: true });
  });

  it.each(['absolute', 'relative'])('pins an %s catalog declared by a custom provider', location => {
    const catalog = location === 'absolute' ? catalogFile : path.basename(catalogFile);
    fs.writeFileSync(configFile, `model_provider = "custom"\nmodel_catalog_json = ${JSON.stringify(catalog)}\n`);
    fs.writeFileSync(catalogFile, '{"models":["original"]}');
    const identity = bind();
    expect(() => assertResearchHarnessCurrent(identity)).not.toThrow();

    // Replace the file at the frozen path without changing config.toml.
    fs.writeFileSync(catalogFile + '.next', '{"models":["modified"]}');
    fs.renameSync(catalogFile + '.next', catalogFile);
    expect(() => assertResearchHarnessCurrent(identity)).toThrow('math_harness_identity_changed');
  });

  it.each([undefined, 'model_provider = "custom"\n'])(
    'retains the historical digest without a declaration (%s)',
    config => {
      if (config !== undefined) fs.writeFileSync(configFile, config);
      fs.writeFileSync(catalogFile, '{"models":[]}');
      const identity = bind();
      expect(identity.configurationDigest).toBe(
        mathDigest(
          canonicalMathJson({
            configuration: [{ name: 'config.toml', sha256: config === undefined ? null : mathDigest(config) }],
            endpoints: {},
          }),
        ),
      );
      fs.writeFileSync(catalogFile, '{}');
      expect(() => assertResearchHarnessCurrent(identity)).not.toThrow();
    },
  );
});
