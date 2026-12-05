import type { WebCommandResult, WebPlan, WebPlanTask } from '../collaboration';

export type DecisionImpact = { receipt: WebCommandResult; current: boolean };
export type DecisionReason = { text: string; source: string };
export type PlanTaskChange = {
  taskId: string;
  kind: 'added' | 'removed' | 'changed';
  fields: (keyof WebPlanTask)[];
  before?: WebPlanTask;
  after?: WebPlanTask;
};
export type PlanDecisionSummary = {
  version: string;
  goals: WebPlanTask[];
  supportTasks: WebPlanTask[];
  entryTasks: WebPlanTask[];
  dependencies: number;
  routes: NonNullable<WebPlan['proofRoutes']>;
  comparison?: { version: string; changes: PlanTaskChange[]; routesChanged: boolean; groupsChanged: boolean };
  impact?: {
    status: 'preview' | 'received' | 'applied' | 'rejected' | 'unknown' | 'stale';
    affectedTaskIds?: string[];
    recheck?: NonNullable<WebCommandResult['edit']>['recheck'];
  };
  reason?: DecisionReason;
};

export type DecisionSummaryProps = {
  plan: WebPlan | null | undefined;
  previousPlan?: WebPlan | null;
  expectedVersion?: string;
  impact?: DecisionImpact;
  reason?: DecisionReason;
  mode?: 'approval' | 'edit';
  onOpenTask?: (taskId: string) => void;
};

export type PlanSummaryView = {
  update(props: Omit<DecisionSummaryProps, 'onOpenTask'>, canOpen: boolean): void;
  free(): void;
};
export type ViewedDecisionPlans = {
  view(plan: WebPlan | null | undefined, scope: string): WebPlan | undefined;
  free(): void;
};

type PlanDecisionSummaryRuntime = {
  PlanDecisionSummaryView: new (root: HTMLElement, english: boolean, openTask: (id: string) => void) => PlanSummaryView;
  ViewedDecisionPlans: new () => ViewedDecisionPlans;
  has_plan_summary_content(plan: WebPlan): boolean;
  summarize_plan_decision(
    plan: WebPlan,
    previousPlan?: WebPlan | null,
    impact?: DecisionImpact,
    reason?: DecisionReason,
  ): PlanDecisionSummary;
};

let runtime: PlanDecisionSummaryRuntime | undefined;

export function setPlanDecisionSummaryRuntime(module: PlanDecisionSummaryRuntime) {
  runtime = module;
}

export function planDecisionSummaryRuntime() {
  return runtime;
}

export function hasPlanSummaryContent(plan: WebPlan): boolean {
  return runtime?.has_plan_summary_content(plan) ?? false;
}

export function summarizePlanDecision(
  plan: WebPlan,
  previousPlan?: WebPlan | null,
  impact?: DecisionImpact,
  reason?: DecisionReason,
): PlanDecisionSummary {
  if (!runtime) throw new Error('The plan decision runtime is unavailable.');
  return runtime.summarize_plan_decision(plan, previousPlan, impact, reason);
}
