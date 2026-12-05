import type { ResearchDiscussionContext } from '../researchProjectTypes';

export type DiscussionDraft = {
  text: string;
  visibility: 'members' | 'public';
  baseline: { statementVersionId?: string; sourceDigest?: string; context?: ResearchDiscussionContext };
};
type DiscussionRuntime = {
  discussion_context_key(context?: ResearchDiscussionContext): string;
  discussion_draft_matches(draft: DiscussionDraft, baseline: DiscussionDraft['baseline']): boolean;
  discussion_context_href(projectId: string, context: ResearchDiscussionContext): string;
};
let runtime: DiscussionRuntime | undefined;

export function setResearchDiscussionRuntime(module: DiscussionRuntime) {
  runtime = module;
}

function discussion() {
  if (!runtime) throw new Error('The research discussion runtime is unavailable');
  return runtime;
}

export const discussionContextKey = (context?: ResearchDiscussionContext) =>
  discussion().discussion_context_key(context);
export const discussionDraftMatches = (draft: DiscussionDraft, baseline: DiscussionDraft['baseline']) =>
  discussion().discussion_draft_matches(draft, baseline);
export const discussionContextHref = (projectId: string, context: ResearchDiscussionContext) =>
  discussion().discussion_context_href(projectId, context);
