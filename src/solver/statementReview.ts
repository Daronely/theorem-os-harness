import type { ProofReferences } from './proofReferences';

export type Backtranslation = {
  mathematics: string;
  assumptions: string[];
  definitions: string[];
  evidenceRefs: string[];
};
export type StatementReview = {
  id: string;
  taskId: string;
  taskDigest: string;
  snapshotDigest: string;
  environmentDigest: string;
  commit: string;
  leanStatement: string;
  intendedStatement: string;
  premises: readonly string[];
  dependencies: { taskId: string; taskDigest: string }[];
  workspace: string;
  files: { path: string; digest: string }[];
  status: 'pending' | 'translating' | 'translated' | 'reviewing' | 'accepted' | 'changes_requested' | 'superseded';
  workerId?: string;
  assignmentId?: string;
  translation?: Backtranslation;
  summary?: string;
  references?: ProofReferences;
};
export type StatementAction = {
  kind: 'backtranslate' | 'statement-review';
  reviewId: string;
  taskId: string;
  taskDigest: string;
  snapshotDigest: string;
  seedCommit: string;
  workspace: string;
  assignmentId?: string;
};
