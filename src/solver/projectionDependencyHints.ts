import { canonicalMathJson, mathDigest } from '../math/mathRuntimeIo';

export type ProjectionDeclaration = Readonly<{ file: string; name: string; declarationDigest: string }>;
export type ProjectionDependencyHint = Readonly<{
  id: string;
  authority: 'unambiguous-source-reference';
  proofAcceptance: 'not-assessed';
  problemReceiptDigest: string;
  sourceCommit: string;
  sourceDigest: string;
  consumer: Readonly<{ taskId: string; taskDigest: string; declaration: ProjectionDeclaration }>;
  /** Named owned declarations from consumer to removed root; intervening syntax commands
   * are bound by sourceDigest and have no invented Lean declaration names. */
  path: readonly ProjectionDeclaration[];
  root: ProjectionDeclaration &
    Readonly<{ removedBecause: 'excluded-original-target' | 'assumed-input' | 'draft-declaration' }>;
}>;

export function projectionDependencyHintId(hint: Omit<ProjectionDependencyHint, 'id'>): string {
  return mathDigest(canonicalMathJson(hint));
}
