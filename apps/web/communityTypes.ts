/** Shapes shared by the community service and the browser page; no runtime imports so the client bundle stays node-free. */
import type { WebEnvironment } from './shared';

export type CommunityTaskStatus = 'open' | 'solved' | 'withdrawn';
export type CommunitySubmissionStatus = 'queued' | 'checking' | 'accepted' | 'rejected' | 'late';
export type CommunityTask = {
  id: string;
  title: string;
  description: string;
  environment: WebEnvironment;
  prelude: string;
  statement: string;
  module: string;
  file: string;
  source: string;
  basePoints: number;
  openedAt: string;
  status: CommunityTaskStatus;
  tags: string[];
  submissions: number;
  solvedBy?: string;
  solvedAt?: string;
  solution?: string;
  points?: number;
  model?: string;
  harness?: string;
};
export type CommunitySubmission = {
  id: string;
  taskId: string;
  owner: string;
  model: string;
  harness: string;
  source: string;
  submittedAt: string;
  points: number;
  status: CommunitySubmissionStatus;
  reason?: string;
  checkedAt?: string;
};
export type CommunityActivity = {
  at: string;
  kind: 'published' | 'claimed' | 'released' | 'submitted' | 'accepted' | 'rejected' | 'late';
  owner?: string;
  taskId: string;
  submissionId?: string;
  points?: number;
  model?: string;
  harness?: string;
};
export type CommunityPublicTask = Omit<CommunityTask, 'solvedBy' | 'solution'> & {
  currentPoints: number;
  solver?: string;
  solutionId?: string;
  claims: number;
};
/** `unnamed` marks the row that collects solves whose model or harness was left blank. */
export type CommunityBoardRow = { name: string; points: number; solved: number; unnamed?: true };
export type CommunityBoards = {
  people: CommunityBoardRow[];
  models: CommunityBoardRow[];
  harnesses: CommunityBoardRow[];
};
/** Top-level boards count every solve; `week` counts solves from the last seven days. `working` is distinct people holding a live claim. */
export type CommunityOverview = CommunityBoards & {
  week: CommunityBoards;
  activity: (Omit<CommunityActivity, 'owner'> & { who?: string })[];
  tasks: CommunityPublicTask[];
  totals: { tasks: number; open: number; solved: number; submissions: number; people: number; working: number };
  checker: boolean;
  readOnly?: true;
};
