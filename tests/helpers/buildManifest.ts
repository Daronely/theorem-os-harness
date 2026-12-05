import fs from 'node:fs';
import { mathDigest } from '../../src/math/mathRuntimeIo';

/** Hashes a disposable manifest fixture without requiring a built release. */
export function fixtureBuildDigest(file: string, _root: string, _bundles: string, expectedDigest?: string) {
  const digest = mathDigest(fs.readFileSync(file));
  if (expectedDigest !== undefined && expectedDigest !== digest) throw new Error('math_build_manifest_changed');
  return digest;
}
