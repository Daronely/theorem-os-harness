import type { WebRun } from '../shared';
import type { WebConversationSummary } from '../conversationTypes';
import type { WebFormalization } from '../formalizationTypes';
import type { ResearchOverviewData, ResearchOverviewProject } from '../researchOverviewTypes';

export type ResearchOverviewAction = {
  id: string;
  kind: 'statement' | 'research' | 'plan' | 'feedback' | 'update';
  title: string;
  href: string;
  updatedAt: string;
  runId?: string;
  conversationId?: string;
};
export type ResearchOverviewCard = {
  id: string;
  title: string;
  updatedAt: string;
  project?: ResearchOverviewProject;
  runs: WebRun[];
  conversations: WebConversationSummary[];
  formalizations: WebFormalization[];
  actions: ResearchOverviewAction[];
};

type OverviewInput = {
  runs: readonly WebRun[];
  conversations: readonly WebConversationSummary[];
  formalizations: readonly WebFormalization[];
  research?: ResearchOverviewData;
};
type Overview = { cards: ResearchOverviewCard[]; actions: ResearchOverviewAction[] };
type ProjectTask = { id: string; version: string };
type VerifiedRun = { run: WebRun; version?: number };

type Runtime = {
  research_overview_project_href(
    projectId: string,
    runId?: string,
    version?: string,
    feedbackId?: string,
    task?: ProjectTask,
  ): string;
  research_overview_verified_runs(card: ResearchOverviewCard): VerifiedRun[];
  research_statement_identity(run: WebRun): string;
  build_research_overview(input: OverviewInput): Overview;
};
let runtime: Runtime | undefined;

export function setResearchOverviewRuntime(module: Runtime) {
  runtime = module;
}

function overviewRuntime() {
  if (!runtime) throw new Error('The research overview browser module is unavailable.');
  return runtime;
}

export function overviewProjectHref(
  projectId: string,
  runId?: string,
  version?: string,
  feedbackId?: string,
  task?: ProjectTask,
) {
  return overviewRuntime().research_overview_project_href(projectId, runId, version, feedbackId, task);
}

export function researchVerifiedRuns(card: ResearchOverviewCard) {
  return overviewRuntime().research_overview_verified_runs(card);
}

export function researchStatementIdentity(run: WebRun) {
  return overviewRuntime().research_statement_identity(run);
}

export function buildResearchOverview(input: OverviewInput) {
  return overviewRuntime().build_research_overview(input);
}
