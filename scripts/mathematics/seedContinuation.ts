#!/usr/bin/env bun
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { continuationSeedCommand } from './continuationSeedCommand';

try {
  process.exitCode = await continuationSeedCommand(
    process.argv.slice(2),
    path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..'),
  );
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
}
