import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { mathDigest, parseMathJson, readMathFile } from './mathRuntimeIo';

export const MATH_RUNTIME_RESOURCES = [
  'openai-cartier-support/environment.json',
  'openai-character-support/environment.json',
  'theorem-os-library/search-data.json',
] as const;
type ResourceFile = (typeof MATH_RUNTIME_RESOURCES)[number];
declare const __THEOREMOS_RESOURCE_DIGESTS__: Readonly<Record<ResourceFile, string>>;

/** Direct commands use checkout resources. Built commands carry copies pinned by their bundle. */
export function readMathRuntimeResource(file: ResourceFile): unknown {
  const packaged = typeof __THEOREMOS_RESOURCE_DIGESTS__ !== 'undefined';
  const directory = typeof __dirname === 'string' ? __dirname : path.dirname(fileURLToPath(import.meta.url));
  const root = path.join(directory, packaged ? 'resources' : '../../resources');
  const { bytes } = readMathFile(path.join(root, file));
  if (packaged && mathDigest(bytes) !== __THEOREMOS_RESOURCE_DIGESTS__[file])
    throw new Error('math_runtime_resource_changed:' + file);
  return parseMathJson(bytes, 'math_runtime_resource_invalid:' + file);
}
