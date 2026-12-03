import prelude from '../../resources/lean/ConditionalProjection.lean?raw';
import { nativeProcess } from '../math/nativeProcess';

export type ConditionalDependency = Readonly<{ theoremName: string; type: string }>;

export type ConditionalProjectionInput = Readonly<{
  theoremName: string;
  writtenName: string;
  declaration: string;
  dependencies: readonly ConditionalDependency[];
}>;

/** Host-only elaborators. The projected theorem remains an ordinary source declaration. */
export const conditionalProjectionPrelude: string = prelude;

export function conditionalProjection(input: ConditionalProjectionInput): { source: string; prelude: string } {
  if (nativeProcess) return { source: nativeProcess.conditionalTaskSource(input), prelude };
  const match = /^(noncomputable\s+)?(theorem|lemma|def|abbrev)\s/u.exec(input.declaration.trimStart());
  const kind = match?.[2],
    prefix = match?.[1] ?? '';
  if (!kind) throw new Error('math_task_conditional_header_unsupported');
  const payload = JSON.stringify(JSON.stringify({ declaration: input.declaration, dependencies: input.dependencies }));
  // The elaborator returns the complete lambda, including implicit/instance binders.
  // Prevent Lean from introducing those binders again before elaborating the term.
  return {
    source:
      prefix +
      kind +
      ' ' +
      input.writtenName +
      ' : theorem_os_conditional_type% ' +
      payload +
      ' :=\n  @(theorem_os_conditional_proof% ' +
      payload +
      ')\n',
    prelude: conditionalProjectionPrelude,
  };
}

export function conditionalExpectedType(
  theoremName: string,
  taskType: string,
  dependencies: readonly ConditionalDependency[],
): string {
  if (nativeProcess) return nativeProcess.conditionalTaskExpected(theoremName, taskType, dependencies);
  return (
    'theorem_os_conditional_expected% ' +
    JSON.stringify(theoremName) +
    ' ' +
    JSON.stringify(taskType) +
    ' ' +
    JSON.stringify(JSON.stringify(dependencies))
  );
}
