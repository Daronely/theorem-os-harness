// Keep every historical context query tied to the exact Lean program the writer used.
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { leanLibrarySymbolCommands } from '../src/math/leanLibrarySymbolsProgram';
import { leanStatementContextCommands } from '../src/math/leanStatementContext';
import { leanStatementContextOptions } from '../src/math/leanStatementSemantic';
const marker = 'TheoremOSFormalizationRootMarker';
const texts: string[] = [];
const programs = Object.fromEntries(
  (['legacy', 'detailed', 'kernel-v1', 'kernel-v2', 'kernel-v3'] as const).map(mode => {
    const command =
      'import Lean\nimport Formalization\n' +
      leanStatementContextCommands(
        [{ id: marker, name: marker }],
        [{ module: 'Formalization', file: 'Formalization.lean' }],
        '.lake/formalization-context.json',
        mode === 'legacy'
          ? undefined
          : { detailedContext: true, ...(mode === 'detailed' ? {} : leanStatementContextOptions(mode)) },
      ) +
      '\n';
    const lines = command.split('\n').map(line => {
      const index = texts.indexOf(line);
      return index >= 0 ? index : texts.push(line) - 1;
    });
    return [mode, lines];
  }),
);
const emptySymbols = leanLibrarySymbolCommands([], 'mathlib');
const symbolQuery = emptySymbols.split('  let requested : List String := []');
if (symbolQuery.length !== 2) throw new Error('Library symbol query insertion point changed');
const output = JSON.stringify({ marker, texts, programs, symbolQuery }) + '\n';
const file = fileURLToPath(new URL('../rust/library/src/formalization/queries.json', import.meta.url));
if (process.argv.includes('--check')) {
  if (fs.readFileSync(file, 'utf8') !== output) throw new Error('Regenerate the native formalization queries.');
} else fs.writeFileSync(file, output);
