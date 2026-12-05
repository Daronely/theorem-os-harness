// Group usage records for the historical TypeScript service.
import type { WebConversationSummary } from './conversationTypes';
import type { WebFormalization } from './formalizationTypes';
import type { ResearchOverviewProject } from './researchOverviewTypes';
import { researchStatementIdentity } from './researchStatementIdentity';
import type { WebRun } from './shared';

type UsageCard = {
  id: string;
  title: string;
  updatedAt: string;
  project?: ResearchOverviewProject;
  runs: WebRun[];
  formalizations: WebFormalization[];
  needsAttention: boolean;
};

export function groupCompatibilityUsage(input: {
  projects: readonly ResearchOverviewProject[];
  runs: readonly WebRun[];
  conversations: readonly WebConversationSummary[];
  formalizations: readonly WebFormalization[];
}) {
  const groups: UsageCard[] = [];
  const byRun = new Map<string, UsageCard>();
  const byFormalization = new Map<string, UsageCard>();
  const unbound = new Map<string, UsageCard>();
  const make = (id: string, title: string, updatedAt: string, project?: ResearchOverviewProject) => {
    const group: UsageCard = { id, title, updatedAt, project, runs: [], formalizations: [], needsAttention: false };
    groups.push(group);
    return group;
  };
  const touch = (group: UsageCard, updatedAt: string) => {
    if (updatedAt > group.updatedAt) group.updatedAt = updatedAt;
  };
  const newest = <T extends { updatedAt: string }>(items: T[]) =>
    items.sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));

  for (const project of input.projects) {
    const group = make(`project:${project.id}`, project.title, project.updatedAt, project);
    for (const binding of project.runs) if (!byRun.has(binding.runId)) byRun.set(binding.runId, group);
    for (const version of project.versions)
      if (version.formalizationId && !byFormalization.has(version.formalizationId))
        byFormalization.set(version.formalizationId, group);
  }
  for (const run of [...input.runs].sort((a, b) => a.createdAt.localeCompare(b.createdAt))) {
    const identity = researchStatementIdentity(run);
    let group = byRun.get(run.id) ?? unbound.get(identity);
    if (!group) {
      group = make(`statement:${run.id}`, run.formalization?.original ?? run.title, run.updatedAt);
      unbound.set(identity, group);
    }
    byRun.set(run.id, group);
    group.runs.push(run);
    touch(group, run.updatedAt);
    const formalizationId = run.formalization?.id ?? run.formalizationId;
    if (formalizationId) byFormalization.set(formalizationId, group);
    const approval = run.observation?.inspection.planApproval;
    if (run.status === 'running' && approval?.status === 'pending' && !approval.leadRevising)
      group.needsAttention = true;
  }
  const statementActions = new Set<string>();
  for (const record of input.formalizations) {
    let group = (record.runId ? byRun.get(record.runId) : undefined) ?? byFormalization.get(record.id);
    if (!group) group = make(`formalization:${record.id}`, record.original, record.updatedAt);
    byFormalization.set(record.id, group);
    group.formalizations.push(record);
    touch(group, record.updatedAt);
  }
  for (const conversation of input.conversations) {
    const group =
      (conversation.runId ? byRun.get(conversation.runId) : undefined) ??
      (conversation.formalizationId ? byFormalization.get(conversation.formalizationId) : undefined);
    if (group) touch(group, conversation.updatedAt);
  }
  for (const group of groups) {
    newest(group.runs);
    newest(group.formalizations);
    for (const record of group.formalizations)
      if (!record.runId && record.humanReview && ['review', 'confirmed'].includes(record.status)) {
        if (statementActions.has(record.id)) continue;
        statementActions.add(record.id);
        group.needsAttention = true;
      }
  }
  return groups.sort(
    (a, b) => Number(b.needsAttention) - Number(a.needsAttention) || b.updatedAt.localeCompare(a.updatedAt),
  );
}
