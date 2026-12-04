import path from 'node:path';

// Legacy example configuration still names the TypeScript source and entry in its pinned checkout.
export function componentPaths(root: string, name: string) {
  if (!/^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/u.test(name) || name.length > 64)
    throw new Error(
      'Use a component name such as my-search: lowercase letters, digits and hyphens, up to 64 characters.',
    );
  return {
    source: path.join(root, 'src/components', `${name}.ts`),
    entry: path.join(root, 'scripts/components', `${name}.ts`),
  };
}
