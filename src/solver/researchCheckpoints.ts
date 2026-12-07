import { canonicalMathJson, mathDigest } from '../math/mathRuntimeIo';
import { ownedSourceDigest } from './cooperativeProof';
import { git, type SolverProblem } from './problem';

export type ResearchCheckpoint = {
  taskDigest: string;
  inputDigest: string;
  outputDigest: string;
  count: number;
  localInputDigest?: string;
  candidateOutputDigest?: string;
  unchangedEvidenceCount?: number;
  candidateStatus?: 'structured-candidate' | 'unclassified-draft';
  paused?: boolean;
  blockerId?: string;
  advisoryCheckpoint?: { scope: string; noProgressStreak: number; contentDigest?: string; inputDigest?: string };
};

export const researchCheckpointOutputDigest = (problem: SolverProblem, worktree: string, commit: string) =>
  mathDigest(
    canonicalMathJson({
      sourceDigest: ownedSourceDigest(problem, worktree, commit),
      notesBlob: git(worktree, ['ls-tree', '--format=%(objectname)', commit, '--', 'RESEARCH.md']),
    }),
  );
