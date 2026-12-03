import fs from 'node:fs';
import path from 'node:path';
import { mathDigest } from '../src/math/mathRuntimeIo';
import { MATH_RUNTIME_RESOURCES } from '../src/math/mathRuntimeResources';

/** Bind the deployed bytes to the command bundle and keep them readable inside the worker tool directory. */
export function buildMathResources(root: string, output: string) {
  const digests = Object.fromEntries(
    MATH_RUNTIME_RESOURCES.map(file => {
      const bytes = fs.readFileSync(path.join(root, 'resources', file));
      const target = path.join(output, 'resources', file);
      fs.mkdirSync(path.dirname(target), { recursive: true });
      fs.writeFileSync(target, bytes);
      return [file, mathDigest(bytes)];
    }),
  );
  return { __THEOREMOS_RESOURCE_DIGESTS__: JSON.stringify(digests) };
}
