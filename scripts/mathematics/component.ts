#!/usr/bin/env bun
import path from 'node:path';
import { existsSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const native = path.join(root, 'target/release/theorem-os');
const args = ['__package', path.join(root, 'bin/math.ts'), 'component', ...process.argv.slice(2)];
const result = existsSync(native)
  ? spawnSync(native, args, { stdio: 'inherit' })
  : spawnSync(
      'cargo',
      [
        'run',
        '--quiet',
        '--locked',
        '--manifest-path',
        path.join(root, 'Cargo.toml'),
        '--bin',
        'theorem-os',
        '--',
        ...args,
      ],
      { stdio: 'inherit' },
    );
if (result.error) console.error(result.error.message);
process.exitCode = result.status ?? 1;
