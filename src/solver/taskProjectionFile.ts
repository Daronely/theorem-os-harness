import { mathConstructionImports, mathConstructionImportSpans } from '../math/mathConstructionSources';
import { maskLeanCommentsAndStrings } from '../math/leanSyntax';
import { nativeProcess } from '../math/nativeProcess';
import { conditionalProjection, type ConditionalDependency } from './conditionalProjection';
import { declarationStartWithDoc } from './taskDeclarationStart';
import { solverProofImports, type SolverSourceConstraints } from './problem';

type Span = { start: number; end: number };
type Conditional = {
  body: number;
  writtenName: string;
  definition: boolean;
  dependencies: readonly ConditionalDependency[];
  terms: (Span & { value: string })[];
};
export type TaskFileProjection = {
  commands: (Span & { replacement?: string })[];
  declarations: (Span & { floor: number; conditional?: Conditional })[];
  modules: string[];
};

/** Render an immutable snapshot using the declaration identities resolved by the projector. */
export function renderTaskFile(problem: SolverSourceConstraints, source: string, edits: TaskFileProjection): string {
  if (nativeProcess) {
    const { trustedFiles, sourceImports, declarations } = problem;
    return nativeProcess.renderTaskFile({ trustedFiles, sourceImports, declarations }, source, edits);
  }
  for (const { start, end, replacement } of edits.commands) {
    // Preserve UTF-16 offsets, including notation tokens outside the BMP.
    const text =
      replacement === undefined ? source.slice(start, end).replace(/[^\r\n]/g, ' ') : replacement.padEnd(end - start);
    source = source.slice(0, start) + text + source.slice(end);
  }
  let prelude: string | undefined;
  for (const { start, end, floor, conditional } of edits.declarations) {
    if (!conditional) {
      source = source.slice(0, declarationStartWithDoc(source, start, floor)) + source.slice(end);
      continue;
    }
    const { body, writtenName, definition, dependencies, terms } = conditional;
    const header = source.slice(start, body - 2);
    const name = (definition ? /^def\s+[^\s(\[{:]+/u : /^(?:theorem|lemma)\s+[^\s(\[{:]+/u).exec(header);
    if (!name || !writtenName || source.slice(body - 2, body) !== ':=')
      throw new Error('math_task_conditional_header_unsupported');
    let text = source.slice(start, end);
    for (const term of terms) text = text.slice(0, term.start - start) + term.value + text.slice(term.end - start);
    const projected = conditionalProjection({ theoremName: writtenName, writtenName, declaration: text, dependencies });
    prelude = projected.prelude;
    source = source.slice(0, start) + projected.source + source.slice(end);
  }
  if (edits.modules.length) {
    const existing = new Set(mathConstructionImports(source));
    const modules = solverProofImports(problem, edits.modules.map(module => `import ${module}\n`).join('')).filter(
      module => !existing.has(module),
    );
    source = modules.map(module => `import ${module}\n`).join('') + source;
  }
  if (prelude) {
    const imports = mathConstructionImportSpans(source);
    const end =
      imports.at(-1)?.end ?? /^(?:\s*(?:module|prelude)\b)*\s*/u.exec(maskLeanCommentsAndStrings(source))![0].length;
    const lean = imports.some(item => item.name === 'Lean') ? '' : 'import Lean\n';
    source = source.slice(0, end) + '\n' + lean + prelude + '\n' + source.slice(end);
  }
  return source;
}
