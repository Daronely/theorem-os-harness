#!/usr/bin/env bun
import path from 'node:path';
import fs from 'node:fs';
import { runSolver } from '../../src/solver/run';
import { openResearchOwner } from '../../src/solver/researchOwner';
import { replayEffect } from './autoLibraryReplay';
import { continuationSeedCommand } from './continuationSeedCommand';

const root = path.resolve(path.dirname(fs.realpathSync(process.argv[1])), '../..');
const args = process.argv.slice(2);
const owner = openResearchOwner(args[0]);
if (owner) args.shift();
const operation =
  !owner && args[0] === '--theoremos-continuation-seed'
    ? continuationSeedCommand(args.slice(1), root, 'runtime')
    : !owner && args[0] === '--theoremos-auto-replay'
      ? replayEffect(args.slice(1), root)
      : runSolver(args, root, undefined, undefined, 'cli', owner);
operation
  .then(
    code => {
      process.exitCode = code;
    },
    error => {
      console.error(error instanceof Error ? error.message : 'math_run_failed');
      process.exitCode = 1;
    },
  )
  .finally(() => owner?.close());
