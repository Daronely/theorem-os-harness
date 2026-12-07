export { MAX_RESEARCH_WORKERS } from './moduleIdentity';
export type ResearchRole = 'lead' | 'researcher' | 'prover' | 'engineer' | 'reviewer';
export type ResearchWorker = Readonly<{
  id: string;
  role: ResearchRole;
  worktree: string;
  ownedFiles: readonly string[];
}>;
