#!/usr/bin/env bun
import path from 'node:path';
import { bootstrapLeanTask, LEAN_TASK_SOURCE_MAX_BYTES } from '../../src/math/leanTask';
import type { LeanTaskEnvironment } from '../../src/math/leanTaskEnvironment';
import { readLibraryPack } from '../../src/math/libraryPacks';
import { readMathText } from '../../src/math/mathRuntimeIo';
import { parseFlags, required } from './arguments';

try {
  const flags = parseFlags(process.argv.slice(2), [
    'source',
    'task-file',
    'workspace',
    'environment',
    'library-pack',
    'definition-targets',
  ]);
  if (flags.has('help')) {
    console.log(
      'Usage: theorem-os bootstrap-lean-task --source FILE --task-file FILE --workspace DIR ' +
        '[--environment ID] [--library-pack FILE] [--definition-targets NAME,NAME]',
    );
  } else {
    const pack = flags.get('library-pack');
    const definitions = flags.get('definition-targets');
    const receipt = bootstrapLeanTask(required(flags, 'workspace'), {
      source: readMathText(path.resolve(required(flags, 'source')), LEAN_TASK_SOURCE_MAX_BYTES),
      task: readMathText(path.resolve(required(flags, 'task-file')), 32 * 1024),
      environment: flags.get('environment') as LeanTaskEnvironment | undefined,
      ...(pack !== undefined && { libraryPack: readLibraryPack(path.resolve(required(flags, 'library-pack'))) }),
      ...(definitions !== undefined && { definitionTargets: definitions.split(',').map(name => name.trim()) }),
    });
    console.log(JSON.stringify(receipt));
  }
} catch (cause) {
  console.error(cause instanceof Error ? cause.message : 'lean_task_preparation_failed');
  process.exitCode = 1;
}
