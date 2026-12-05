import type { WebEvent, WebRun, WebRunStatus } from '../shared';
import type { WebExplainAnswer, WebExplainTurn } from '../explain';
import type { WebApi } from './collaborationUi';
import { decodeLeanMarks, setLeanMessagesRuntime, type LeanMessagesRuntime } from './leanMessages';
import type {
  TrajectoryCheck,
  TrajectoryContext,
  TrajectoryDelivery,
  TrajectoryEdit,
  TrajectoryGuidance,
  TrajectoryIndex,
  TrajectoryPage,
  TrajectoryPlan,
  TrajectoryVersion,
  TrajectoryVersionDetail,
} from '../trajectory';

/** What the browser has of one run's trajectory: merged pages, bounded like the server index. */
export type TrajectoryData = {
  instance?: string;
  revision: number;
  cursor: number;
  events: WebEvent[];
  versions: Map<string, TrajectoryVersion>;
  plans: Map<number, TrajectoryPlan>;
  deliveries: Map<string, TrajectoryDelivery>;
  guidance: Map<string, TrajectoryGuidance>;
  edits: Map<string, TrajectoryEdit>;
  context: TrajectoryContext;
  dropped: TrajectoryIndex['dropped'];
};
export const emptyTrajectory = (): TrajectoryData => ({
  revision: 0,
  cursor: 0,
  events: [],
  versions: new Map(),
  plans: new Map(),
  deliveries: new Map(),
  guidance: new Map(),
  edits: new Map(),
  context: { workers: [], targets: [] },
  dropped: { events: 0, versions: 0, plans: 0, deliveries: 0, guidance: 0, edits: 0 },
});

export type TimelineInput = {
  items: readonly { step: TrajectoryStep; key: string }[];
  events: WebEvent[];
  run: Pick<WebRun, 'createdAt' | 'finishedAt' | 'status'>;
  order: string[];
  names: [string, string][];
  tasks: [string, string][];
  now: number;
  laneLimit: number;
};
export type TimelineAction = (
  ...args: ['window', number, number] | ['cursor', string, string] | ['reveal', string] | ['clear']
) => void;
export type TimelineView = {
  update(input: string, window: number[], cursor: string[]): void;
  free(): void;
};

export type TrajectoryRuntime = LeanMessagesRuntime & {
  TrajectoryQuestions: new (
    initialQuestion: string,
    missingKey: string,
    formatError: (error: unknown) => string,
    followUpTurns: number,
  ) => TrajectoryQuestions;
  TrajectoryReading: new (steps: readonly TrajectoryStep[]) => TrajectoryReading;
  TrajectoryTimelineView: new (
    root: HTMLElement,
    translate: typeof import('../i18n').t,
    workerPhaseLabel: (phase: string) => string | undefined,
    action: TimelineAction,
  ) => TimelineView;
  TrajectoryPages: new (
    window: Window,
    id: string,
    data: TrajectoryData,
    request: WebApi,
    formatError: (error: unknown) => string,
    changed: (change: 'page' | 'done' | 'wake' | 'version') => void,
  ) => TrajectoryPages;
  workbench_trajectory_version_key(ref: TrajectoryRef): string;
  workbench_trajectory_check_marks(
    checks: TrajectoryVersionDetail['checks'],
    ids: readonly string[],
    file: string,
    lineCount: number,
  ): string;
  workbench_trajectory_feedback(
    checks: TrajectoryVersionDetail['checks'],
    ids: readonly string[],
    file: string | undefined,
    lineCount: number,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_source_pending(
    error: string | undefined,
    key: string,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_source_code(
    source: string | undefined,
    file: string,
    checks: TrajectoryVersionDetail['checks'],
    failed: readonly string[] | undefined,
    guiding: boolean,
    key: string,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_source_diff(
    before: string | undefined,
    after: string | undefined,
    folded: boolean,
    key: string,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_source_feedback(
    source: string | undefined,
    file: string | undefined,
    checks: TrajectoryVersionDetail['checks'],
    ids: readonly string[],
    askable: boolean,
    key: string,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_axis(
    input: string,
    translate: typeof import('../i18n').t,
    workerPhaseLabel: (phase: string) => string | undefined,
  ): string;
  workbench_trajectory_merge(current: TrajectoryData, page: TrajectoryPage): TrajectoryData;
  workbench_trajectory_build(input: string): string;
  workbench_trajectory_tally(steps: string, data: string): string;
  workbench_trajectory_step_content(
    step: string,
    context: string,
    translate: typeof import('../i18n').t,
    localize: typeof import('../i18n').localizeText,
    eventLabel: (event: WebEvent) => string,
    phaseLabel: (phase: string) => string | undefined,
  ): string;
  workbench_trajectory_outcome_text(
    outcome: TrajectoryOutcome,
    headline: string | undefined,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_delivery_title(kind: string, translate: typeof import('../i18n').t): string;
  workbench_trajectory_heading_markup(
    mode: string,
    simple: boolean,
    showTitle: boolean,
    summary: string | undefined,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_filter_markup(input: string, translate: typeof import('../i18n').t): string;

  workbench_trajectory_tally_markup(
    steps: string,
    data: string,
    view: string,
    translate: typeof import('../i18n').t,
  ): string;
  workbench_trajectory_plan_markup(
    plan: string,
    first: boolean,
    names: string,
    detailKey: string,
    translate: typeof import('../i18n').t,
    localize: typeof import('../i18n').localizeText,
  ): string;
  workbench_trajectory_task_names(data: string): string;
  workbench_trajectory_step_tasks(step: TrajectoryStep): string[];
  workbench_trajectory_retry_runs<T extends { step: TrajectoryStep }>(items: readonly T[]): T[][];
  workbench_trajectory_same_words(a: string, b: string): 'whole' | 'shown' | undefined;
};

export type TrajectoryReading = {
  readonly last_proof?: number;
  readonly submitted_proofs: number;
  keys(): string[];
  tasks(): string[];
  readable_count(simple: boolean): number;
  matches_task(index: number, task: string): boolean;
  select(simple: boolean, task: string, start?: number, end?: number): Uint32Array;
  latest_attempt(tasks: readonly string[], outcome: 'passed' | 'failed', saved: boolean): number | undefined;
  free(): void;
};

export type ExplainRequest = {
  taskId: string;
  commit: string;
  taskVersion?: string;
  receiptId: string;
  checkAt: number;
  question: string;
  turns: WebExplainTurn[];
  apiKey?: string;
};
export type ExplainAsk = (run: WebRun, request: ExplainRequest, signal: AbortSignal) => Promise<WebExplainAnswer>;
export type QuestionKey =
  { source: 'saved'; ending: string } | { source: 'server' } | { source: 'remembered' } | { source: 'none' };
export type QuestionPanel = {
  update(run: WebRun, key: QuestionKey): void;
  free(): void;
};
type TrajectoryQuestions = {
  forget_run(run: string): void;
  mount_panel(
    root: HTMLElement,
    settings: {
      run: WebRun;
      reference: TrajectoryRef;
      focus: string;
      id: string;
      english: boolean;
      questionLimit: number;
    },
    ask: ExplainAsk,
    keyFor: (run: WebRun) => QuestionKey,
  ): QuestionPanel;
};
export type LoadedVersion =
  { status: 'loading' } | { status: 'ready'; detail: TrajectoryVersionDetail } | { status: 'failed'; error: string };

export type TrajectoryPages = {
  readonly data: TrajectoryData;
  readonly pending?: Promise<void>;
  readonly loaded: boolean;
  readonly fetched_for?: string;
  readonly retry_at?: number;
  readonly error?: string;
  schedule(mark: string, canRetry: boolean): void;
  fetch(mark: string): Promise<void>;
  version_detail(ref: TrajectoryRef): LoadedVersion;
  retry_version(ref: TrajectoryRef): void;
  reset(): void;
  suspend(): void;
  dispose(): void;
};
let runtime: TrajectoryRuntime;

export function setTrajectoryRuntime(module: TrajectoryRuntime) {
  runtime = module;
  setLeanMessagesRuntime(module);
}

export function createTrajectoryPages(...args: ConstructorParameters<TrajectoryRuntime['TrajectoryPages']>) {
  return new runtime.TrajectoryPages(...args);
}

export function createTrajectoryTimeline(...args: ConstructorParameters<TrajectoryRuntime['TrajectoryTimelineView']>) {
  return new runtime.TrajectoryTimelineView(...args);
}

export function createTrajectoryReading(steps: readonly TrajectoryStep[]) {
  return new runtime.TrajectoryReading(steps);
}

export function createTrajectoryQuestions(...args: ConstructorParameters<TrajectoryRuntime['TrajectoryQuestions']>) {
  return new runtime.TrajectoryQuestions(...args);
}

export function trajectoryVersionKey(ref: TrajectoryRef): string {
  return runtime.workbench_trajectory_version_key(ref);
}

const savedLineCount = (source: string) => source.split(/\r\n?|\n/u).length - Number(/(?:\r|\n)$/u.test(source));

export function trajectoryCheckMarks({ source, checks }: TrajectoryVersionDetail, ids: readonly string[]) {
  if (source) {
    return decodeLeanMarks(
      runtime.workbench_trajectory_check_marks(checks, ids, source.file, savedLineCount(source.source)),
    );
  }
}

export function trajectoryFeedback(
  { source, checks }: TrajectoryVersionDetail,
  ids: readonly string[],
  translate: typeof import('../i18n').t,
) {
  return runtime.workbench_trajectory_feedback(
    checks,
    ids,
    source?.file,
    source ? savedLineCount(source.source) : 0,
    translate,
  );
}

export function trajectorySourcePending(...args: Parameters<TrajectoryRuntime['workbench_trajectory_source_pending']>) {
  return runtime.workbench_trajectory_source_pending(...args);
}

export function trajectorySourceCode(...args: Parameters<TrajectoryRuntime['workbench_trajectory_source_code']>) {
  return runtime.workbench_trajectory_source_code(...args);
}

export function trajectorySourceDiff(...args: Parameters<TrajectoryRuntime['workbench_trajectory_source_diff']>) {
  return runtime.workbench_trajectory_source_diff(...args);
}

export function trajectorySourceFeedback(
  ...args: Parameters<TrajectoryRuntime['workbench_trajectory_source_feedback']>
) {
  return runtime.workbench_trajectory_source_feedback(...args);
}

export function trajectoryAxis(...args: Parameters<TrajectoryRuntime['workbench_trajectory_axis']>) {
  return runtime.workbench_trajectory_axis(...args);
}

export function mergeTrajectory(current: TrajectoryData, page: TrajectoryPage): TrajectoryData {
  return runtime.workbench_trajectory_merge(current, page);
}

function trajectoryInput(data: TrajectoryData) {
  return {
    ...data,
    versions: [...data.versions.values()],
    plans: [...data.plans.values()],
    deliveries: [...data.deliveries.values()],
    guidance: [...data.guidance.values()],
    edits: [...data.edits.values()],
  };
}

export type TrajectoryOutcome = 'passed' | 'failed' | 'conditional' | 'running';
export type TrajectoryRef = { version: TrajectoryVersion; check?: TrajectoryCheck };
export type RecheckResult = { taskId: string; passed: boolean; conditional?: boolean; ref?: TrajectoryRef };
export type TrajectoryStep = { at: number } & (
  | { kind: 'problem'; targets: string[] }
  | { kind: 'plan'; plan: TrajectoryPlan; first: boolean; workerId?: string }
  | {
      kind: 'attempt';
      taskId: string;
      workerId?: string;
      number: number;
      outcome: TrajectoryOutcome;
      ref?: TrajectoryRef;
      reused: boolean;
      integrated: boolean;
      previous?: TrajectoryRef;
      note?: string;
    }
  | {
      kind: 'proof';
      assembled: boolean;
      workerId?: string;
      number: number;
      outcome: TrajectoryOutcome;
      ref?: TrajectoryRef;
    }
  | { kind: 'recheck'; results: RecheckResult[] }
  | { kind: 'edit'; edit: TrajectoryEdit; plan?: TrajectoryPlan; results: RecheckResult[] }
  | { kind: 'guidance'; guidance: TrajectoryGuidance }
  | { kind: 'approval'; event: WebEvent }
  | { kind: 'delivery'; delivery: TrajectoryDelivery }
  | { kind: 'evaluation'; outcome: TrajectoryOutcome; status?: string }
  | { kind: 'notice'; event: WebEvent; count: number }
  | { kind: 'stop'; event: WebEvent }
  | { kind: 'end'; status: WebRunStatus }
  | { kind: 'live'; workers: { id: string; phase: string; task?: string }[] }
);

export type TrajectoryInput = {
  data: TrajectoryData;
  status: WebRunStatus;
  createdAt: string;
  finishedAt?: string;
  /** Agents of the latest observation, for the "in progress" line of a running run. */
  live?: readonly { id: string; phase: string; task?: string }[];
};

export type TrajectoryStepContent = {
  title: string;
  code: boolean;
  meta: string[];
  badge: [string, 'passed' | 'failed' | 'warning' | 'running' | 'human' | 'muted' | 'plain'] | null;
  body: string;
  continuation: import('../shared').WebContinuation | null;
};

export function trajectoryStepContent(
  ...args: Parameters<TrajectoryRuntime['workbench_trajectory_step_content']>
): TrajectoryStepContent {
  return JSON.parse(runtime.workbench_trajectory_step_content(...args));
}

export function trajectoryOutcomeText(...args: Parameters<TrajectoryRuntime['workbench_trajectory_outcome_text']>) {
  return runtime.workbench_trajectory_outcome_text(...args);
}

export function trajectoryDeliveryTitle(...args: Parameters<TrajectoryRuntime['workbench_trajectory_delivery_title']>) {
  return runtime.workbench_trajectory_delivery_title(...args);
}

export function trajectoryHeadingMarkup(...args: Parameters<TrajectoryRuntime['workbench_trajectory_heading_markup']>) {
  return runtime.workbench_trajectory_heading_markup(...args);
}

export function trajectoryFilterMarkup(...args: Parameters<TrajectoryRuntime['workbench_trajectory_filter_markup']>) {
  return runtime.workbench_trajectory_filter_markup(...args);
}

export function buildTrajectory(input: TrajectoryInput): TrajectoryStep[] {
  return JSON.parse(
    runtime.workbench_trajectory_build(JSON.stringify({ ...input, data: trajectoryInput(input.data) })),
  );
}

/** The tasks a step is about, for the task filter; steps about the whole problem have none. */
export function stepTasks(step: TrajectoryStep): string[] {
  return runtime.workbench_trajectory_step_tasks(step);
}

/**
 * The list with each task's consecutive attempts as one entry: attempts of the same task with nothing else about that
 * task between them (other tasks' steps and short notices may come between). An entry of several attempts stands where
 * its last attempt does, the one that settled or replaced the earlier ones; a lone attempt is an entry of its own.
 */
export function retryRuns<T extends { step: TrajectoryStep }>(items: readonly T[]): T[][] {
  return runtime.workbench_trajectory_retry_runs(items);
}

/**
 * Whether two objectives read the same apart from whitespace. Objectives arrive clipped with "…", and extra spaces move
 * the clip, so two clipped ones compare over the shorter shown part; what lies past it is unknown ('shown').
 */
export function sameWords(a: string, b: string): 'whole' | 'shown' | undefined {
  return runtime.workbench_trajectory_same_words(a, b);
}

/** A task as the trajectory names it: its theorem's last name, from the latest plan that names it, or else from its own
 * checks when every one of them is about the same single theorem (a run without a plan). */
export function trajectoryTaskNames(data: TrajectoryData): Map<string, string> {
  return new Map(JSON.parse(runtime.workbench_trajectory_task_names(JSON.stringify(trajectoryInput(data)))));
}

/** One Agent's share of a run: the tasks it tried, how its last try of each came out and how many task checks it took, and its other steps. */
export type AgentTally = {
  id: string;
  tasks: string[];
  passed: number;
  conditional: number;
  attempts: number;
  proofs: number;
  provedProofs: number;
  assembled: number;
  plans: number;
  reports: number;
};
/** The run's closing account. `partial`: a retention limit dropped records, so the counts are lower bounds. */
export type TrajectoryTally = { checks: number; attempts: number; partial: boolean; agents: AgentTally[] };

/**
 * Counts a run's Lean checks and attempts from its steps. A check is one verification: the copies of an assembled
 * check stored under each goal task (same commit, same time) are one, and a step whose check was not recorded still
 * stands for one. An attempt is a task check or a whole proof an Agent submitted; a reused check and the host's
 * assembly are not attempts. Each Agent's tasks are judged by its own last try of them.
 */
export function trajectoryTally(steps: readonly TrajectoryStep[], data: TrajectoryData): TrajectoryTally {
  return JSON.parse(runtime.workbench_trajectory_tally(JSON.stringify(steps), JSON.stringify(trajectoryInput(data))));
}

export function trajectoryTallyMarkup(
  steps: readonly TrajectoryStep[],
  data: TrajectoryData,
  view: { duration: string; planned: number; simple: boolean; names: Map<string, string>; tasks: Map<string, string> },
  translate: typeof import('../i18n').t,
) {
  return runtime.workbench_trajectory_tally_markup(
    JSON.stringify(steps),
    JSON.stringify(trajectoryInput(data)),
    JSON.stringify({ ...view, names: Object.fromEntries(view.names), tasks: Object.fromEntries(view.tasks) }),
    translate,
  );
}

export function trajectoryPlanMarkup(
  plan: TrajectoryPlan,
  first: boolean,
  tasks: Map<string, string>,
  detailKey: string,
  translate: typeof import('../i18n').t,
  localize: typeof import('../i18n').localizeText,
) {
  return runtime.workbench_trajectory_plan_markup(
    JSON.stringify(plan),
    first,
    JSON.stringify(Object.fromEntries(tasks)),
    detailKey,
    translate,
    localize,
  );
}
