import type { ResearchFeedback, ResearchFeedbackTarget } from '../researchProjectTypes';
import type { WebGuidanceRecord } from '../collaboration';

export type GuidanceFeedbackKey = { projectId: string; runId: string; requestId: string; statementVersionId?: string };
export type GuidanceOutcomeModel = {
  recorded: boolean;
  delivery?: ResearchFeedback['delivery'];
  decision?: ResearchFeedback['decision'];
  execution?: ResearchFeedback['execution'];
  target?: ResearchFeedbackTarget;
  projectId?: string;
  taskRefs: { id: string; version: string }[];
  decisionTaskRefs: { id: string; version: string }[];
  evidenceRefs: string[];
};

type RunGuidanceFeedbackKey = Omit<GuidanceFeedbackKey, 'projectId'>;
type GuidanceOutcomeView = {
  update(
    feedback: ResearchFeedback | undefined,
    guidance: WebGuidanceRecord | undefined,
    english: boolean,
    canOpenRunTask: boolean,
  ): void;
  free(): void;
};

type GuidanceOutcomeRuntime = {
  find_guidance_feedback(
    records: readonly ResearchFeedback[],
    key: RunGuidanceFeedbackKey & { projectId?: string },
  ): ResearchFeedback | undefined;
  guidance_outcome(feedback?: ResearchFeedback, guidance?: WebGuidanceRecord): GuidanceOutcomeModel;
  GuidanceOutcomeView: new (root: HTMLElement) => GuidanceOutcomeView;
};

let runtime: GuidanceOutcomeRuntime | undefined;

export function setGuidanceOutcomeRuntime(module: GuidanceOutcomeRuntime) {
  runtime = module;
}

export function mountGuidanceOutcome(root: HTMLElement) {
  return runtime ? new runtime.GuidanceOutcomeView(root) : undefined;
}

export function findGuidanceFeedback(
  records: readonly ResearchFeedback[],
  key: GuidanceFeedbackKey,
): ResearchFeedback | undefined {
  return runtime?.find_guidance_feedback(records, key);
}

/** The caller has already filtered these records by the run's project and statement bindings. */
export function findRunGuidanceFeedback(
  records: readonly ResearchFeedback[],
  key: RunGuidanceFeedbackKey,
): ResearchFeedback | undefined {
  return runtime?.find_guidance_feedback(records, key);
}

export function guidanceOutcome(feedback?: ResearchFeedback, guidance?: WebGuidanceRecord): GuidanceOutcomeModel {
  return (
    runtime?.guidance_outcome(feedback, guidance) ?? {
      recorded: false,
      taskRefs: [],
      decisionTaskRefs: [],
      evidenceRefs: [],
    }
  );
}
