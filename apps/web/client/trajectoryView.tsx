import { render, type ComponentChildren } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import type { WebContinuation, WebRun } from '../shared';
import { webExplainLimits } from '../explain';
import { summarizeGoals } from '../report';
import { formatDuration, readableDuration, stoppedLabel } from '../presentation';
import {
  buildTrajectory,
  createTrajectoryPages,
  createTrajectoryQuestions,
  createTrajectoryReading,
  emptyTrajectory,
  retryRuns,
  trajectorySourceCode,
  trajectorySourceDiff,
  trajectorySourceFeedback,
  trajectorySourcePending,
  trajectoryDeliveryTitle,
  trajectoryOutcomeText,
  trajectoryFilterMarkup,
  trajectoryHeadingMarkup,
  trajectoryStepContent,
  trajectoryTallyMarkup,
  trajectoryTaskNames,
  trajectoryVersionKey as detailKey,
  type ExplainAsk,
  type LoadedVersion,
  type TrajectoryData,
  type TrajectoryOutcome,
  type TrajectoryPages,
  type QuestionKey,
  type QuestionPanel,
  type TrajectoryReading,
  type TrajectoryRef,
  type TrajectoryStep,
} from './trajectory';
import { readableMessage } from './activityReader';
import { taskNames } from './agentRoute';
import { tokenText, totalTokens } from './collaborationView';
import { detailLevel, onDetailLevel, setDetailLevel } from './detailLevel';
import { clockTime, errorText, workerNames, workerPhaseLabel, type WebApi } from './collaborationUi';
import { renderSection } from './ui/Section';
import { Icon } from './ui/Icon';
import { revealSteps } from './motion';
import { SideViewer } from './ui/SideViewer';
import { TrajectoryTimeline } from './ui/TrajectoryTimeline';
import { locale, localizeText, t } from '../i18n';
import { buildResearchRoadmap } from './researchRoadmap';
import { ResearchRoadmap } from './ui/ResearchRoadmap';
import { recordedSolutionRoute } from './solutionRoute';
import { SolutionRouteGraph } from './ui/SolutionRouteGraph';

const limits = {
  runs: 20,
  recent: 150,
  chips: 12,
  folds: 400,
  lane: 600,
};
// Within this distance of the bottom the reader is at the latest step, and new steps keep the view there.
const followSlack = 48;
type Tone = 'passed' | 'failed' | 'warning' | 'running' | 'human' | 'muted' | 'plain';
type StepOf<K extends TrajectoryStep['kind']> = Extract<TrajectoryStep, { kind: K }>;
const outcomeTone = (outcome: TrajectoryOutcome): Tone =>
  outcome === 'passed' ? 'passed' : outcome === 'failed' ? 'failed' : outcome === 'conditional' ? 'warning' : 'running';
function stepTone(step: TrajectoryStep): Tone {
  if (step.kind === 'attempt' || step.kind === 'proof' || step.kind === 'evaluation') return outcomeTone(step.outcome);
  if (step.kind === 'recheck') return step.results.some(result => !result.passed) ? 'failed' : 'passed';
  if (step.kind === 'edit') return step.edit.status === 'rejected' ? 'warning' : 'human';
  if (step.kind === 'guidance') return 'human';
  if (step.kind === 'approval') return step.event.type === 'plan_approved' ? 'human' : 'warning';
  if (step.kind === 'delivery')
    return step.delivery.status === 'accepted' || step.delivery.status === 'verified'
      ? 'passed'
      : step.delivery.status === 'changes_requested'
        ? 'warning'
        : step.delivery.status === 'failed'
          ? 'failed'
          : 'plain';
  if (step.kind === 'notice') return 'muted';
  if (step.kind === 'stop') return step.event.type === 'cancelled' ? 'muted' : 'failed';
  if (step.kind === 'end')
    return step.status === 'error' ? 'failed' : step.status === 'cancelled' ? 'muted' : 'warning';
  if (step.kind === 'live') return 'running';
  return 'plain';
}
// A failed step is marked by a small red dot alone (drawn in CSS): failing is how proving goes, not an alarm.
const toneIcons: Partial<Record<Tone, string>> = { passed: 'check', warning: 'triangle-alert', human: 'user-round' };
const toneText: Partial<Record<Tone, string>> = { passed: t('通过'), failed: t('未通过'), running: t('进行中') };
const modeLabels: Record<Mode, string> = {
  code: t('看代码'),
  diff: t('对比上一版'),
  feedback: t('看 Lean 反馈'),
  ask: t('问为什么'),
  finding: t('展开全文'),
};
const kindIcons: Partial<Record<TrajectoryStep['kind'], string>> = { problem: 'book-open', plan: 'list-ordered' };
function Marker(props: { step: TrajectoryStep; tone: Tone }) {
  const icon = toneIcons[props.tone] ?? kindIcons[props.step.kind];
  return (
    <span class="trajectory-marker" aria-hidden="true">
      {props.tone === 'running' ? <span class="pulse-dot" /> : icon ? <Icon name={icon} /> : null}
    </span>
  );
}
/** The shape of a few steps while the trajectory is first read. */
const StepsLoading = () => (
  <div class="skeleton-block" aria-busy="true">
    <ol class="skeleton-steps" aria-hidden="true">
      {[58, 76, 44].map(width => (
        <li key={width}>
          <i class="skeleton-dot" />
          <i style={{ width: `${width}%` }} />
        </li>
      ))}
    </ol>
    <p class="trajectory-loading">{t('正在读取…')}</p>
  </div>
);
type Mode = 'code' | 'diff' | 'feedback' | 'ask' | 'finding';
type Panel = { key: string; mode: Mode };
type Item = { step: TrajectoryStep; key: string; index: number };
/** Where the key for a question comes from; with none, the panel asks for one and keeps it on this page only. */
export type ExplainKey = QuestionKey;
/** What a reader may do with a run of their own: start a new run from a version, and ask why a version failed. */
export type OwnRunActions = {
  allowed(run: WebRun): boolean;
  start(run: WebRun, from: WebContinuation): void;
  explain?: {
    key(run: WebRun): ExplainKey;
    ask: ExplainAsk;
  };
};
type Built = {
  key: string;
  steps: TrajectoryStep[];
  keys: string[];
  order: string[];
  names: Map<string, string>;
  reader: TrajectoryReading;
};
type RunState = {
  readonly data: TrajectoryData;
  pages: TrajectoryPages;
  task: string;
  all: boolean;
  folded: boolean;
  panel?: Panel;
  built?: Built;
  code?: { key: string; detail: Extract<LoadedVersion, { status: 'ready' }>['detail']; html: string };
  comparison?: { key: string; html: string };
  /** Steps the reader opened or closed, against the default (open unless passed). */ open: Map<string, boolean>;
  /** While the run goes on: whether new steps keep the view at the bottom, and what it was last pinned to. */
  follow: boolean;
  pinned?: string;
  seen: Set<string>;
  /** A stretch of the time overview the steps are limited to, and the block the keyboard is on. */
  window?: { start: number; end: number };
  cursor?: [string, string];
  mode: 'roadmap' | 'steps';
  mapNode?: string;
};
type Ctx = {
  run: WebRun;
  state: RunState;
  names: Map<string, string>;
  tasks: Map<string, string>;
  key: string;
  index: number;
  lastProof?: TrajectoryStep;
  proofs: number;
  candidate: boolean;
  simple: boolean;
  /** Token use of each task, shown on its latest attempt in the detailed view. */ usage: Map<string, number>;
  /** For an attempt inside its task's run of consecutive attempts: whether it is the last of them. */ retry?: {
    latest: boolean;
  };
};
type Content = { title: ComponentChildren; meta?: string[]; badge?: [string, Tone]; body?: ComponentChildren };

const toneClass = (tone: Tone) =>
  tone === 'running' || tone === 'passed' || tone === 'failed' || tone === 'warning' ? tone : '';
const elapsed = (ms: number) => `+${formatDuration(Math.max(0, ms))}`;
const time = (value: string | undefined) => (value ? Date.parse(value) : Number.NaN);
const live = (run: WebRun) => run.status === 'queued' || run.status === 'running';
const atEnd = (viewport: HTMLElement) =>
  viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight <= followSlack;
const settledStep = (step: TrajectoryStep) => stepTone(step) === 'passed';
function Tally(props: {
  run: WebRun;
  steps: readonly TrajectoryStep[];
  data: TrajectoryData;
  names: Map<string, string>;
  tasks: Map<string, string>;
  order: readonly string[];
  simple: boolean;
}) {
  const took = time(props.run.finishedAt) - time(props.run.createdAt);
  const html = trajectoryTallyMarkup(
    props.steps,
    props.data,
    {
      duration: Number.isFinite(took) ? readableDuration(took) : '',
      planned: props.run.observation?.inspection.tasks.length ?? props.order.length,
      simple: props.simple,
      names: props.names,
      tasks: props.tasks,
    },
    t,
  );
  return html ? (
    <section
      class="trajectory-tally"
      data-trajectory-tally
      aria-labelledby="trajectory-tally-heading"
      dangerouslySetInnerHTML={{ __html: html }}
    />
  ) : null;
}

function AskPanel(props: {
  run: WebRun;
  reference: TrajectoryRef;
  focusKey: string;
  index: number;
  questions: ReturnType<typeof createTrajectoryQuestions>;
  explain: NonNullable<OwnRunActions['explain']>;
}) {
  const host = useRef<HTMLDivElement>(null);
  const panel = useRef<QuestionPanel>();
  const { run, reference, focusKey, index, questions, explain } = props;
  useLayoutEffect(() => {
    const view = questions.mount_panel(
      host.current!,
      {
        run,
        reference,
        focus: focusKey,
        id: `trajectory-ask-${index}`,
        english: locale === 'en',
        questionLimit: webExplainLimits.question,
      },
      explain.ask,
      explain.key,
    );
    panel.current = view;
    return () => {
      view.free();
      panel.current = undefined;
    };
  }, [questions, run.id, focusKey, detailKey(reference)]);
  useLayoutEffect(() => panel.current?.update(run, explain.key(run)));
  return <div class="trajectory-ask" ref={host} />;
}

/** Reads incremental trajectory pages and loads each saved version when its panel opens. */
export class TrajectoryView {
  private states = new Map<string, RunState>();
  private root?: HTMLElement;
  private run?: WebRun;
  /** Result-page overview shares this reader and its per-run cache with the dedicated roadmap tab. */
  private overviewAction?: (nodeId: string) => void;
  private viewport?: HTMLElement;
  private lastTop = 0;
  /** The steps last drawn, and where: which of them are new to a reader following the run. */
  private drawn?: { root: HTMLElement; run: string; keys: Set<string>; data?: string };
  private questions?: ReturnType<typeof createTrajectoryQuestions>;
  /** The step the result tab asked for, shown once the run's trajectory is read: a task's checked code, or why the latest failed check failed. */
  private wanted?: { runId: string; target: 'checked' | 'failed'; taskIds: readonly string[] };

  /**
   * `guide` opens the run's guidance draft with `text` in it, addressed to `taskId` when given. For runs `own.allowed`
   * accepts (not the sample), `own.start` opens a new draft that starts from a recorded version and `own.explain`
   * answers questions about a failed one.
   */
  constructor(
    private readonly api: WebApi,
    private readonly guide?: (run: WebRun, text: string, taskId?: string) => void,
    private readonly own?: OwnRunActions,
  ) {
    onDetailLevel(() => this.render());
    document.addEventListener('visibilitychange', () => this.resumeRead());
    window.addEventListener('offline', () => this.resumeRead());
  }

  resumeRead() {
    if (this.run && this.states.get(this.run.id)?.pages.retry_at !== undefined) this.schedule(this.run);
  }

  /** Shows `run` in `root`; without them the view stops drawing but keeps each run's trajectory for the next visit. */
  update(root?: HTMLElement, run?: WebRun, overviewAction?: (nodeId: string) => void) {
    // The panel drops a tab's host without unmounting what was drawn into it; its effects (the viewer's observers) end here.
    if (this.root && this.root !== root) render(null, this.root);
    // A request for a step is for the view it was made in.
    if (this.wanted && this.wanted.runId !== run?.id) this.wanted = undefined;
    this.overviewAction = overviewAction;
    if (this.run && (!root || this.run.id !== run?.id)) this.states.get(this.run.id)?.pages.suspend();
    if (!root || !run) {
      this.root = undefined;
      this.run = undefined;
      return;
    }
    // A fresh host (another tab, another run) starts again at the latest step while the run goes on.
    if (this.root !== root || this.run?.id !== run.id) {
      const state = this.state(run.id);
      state.pinned = undefined;
      state.follow = true;
    }
    this.root = root;
    this.run = run;
    this.watch(root);
    this.schedule(run);
    this.render();
  }

  /** A result-page node opens this same run and its saved details in the roadmap tab. */
  showNode(runId: string, nodeId: string) {
    if (this.run?.id !== runId) return;
    const state = this.state(runId);
    state.mode = 'roadmap';
    state.mapNode = nodeId;
    state.panel = undefined;
    const built = this.built(this.run, state),
      tasks = new Map([...taskNames(this.run.observation?.inspection.tasks ?? []), ...built.names]);
    const node = buildResearchRoadmap({
      data: state.data,
      steps: built.steps,
      status: this.run.status,
      tasks,
      taskDetails: this.run.observation?.inspection.tasks,
      originalSource: this.run.source,
    }).nodes.find(item => item.id === nodeId);
    const index = node?.stepIndexes.at(-1);
    if (index !== undefined && built.keys[index]) state.open.set(built.keys[index]!, true);
    this.render();
  }

  /** A chat task link opens the recorded node after the first trajectory read, then brings it into view. */
  async showTask(runId: string, taskId: string): Promise<boolean> {
    if (this.run?.id !== runId || !this.run.observation?.inspection.tasks.some(task => task.id === taskId))
      return false;
    const root = this.root,
      state = this.state(runId);
    if (!state.pages.loaded) await state.pages.fetch(this.mark(this.run));
    if (this.run?.id !== runId || this.root !== root || !root?.isConnected) return false;
    this.showNode(runId, `task:${taskId}`);
    const node = root.querySelector<HTMLElement>(`[data-roadmap-node="task:${CSS.escape(taskId)}"]`);
    if (!node) return false;
    node.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    node.focus({ preventScroll: true });
    return true;
  }

  /**
   * Opens a step of the run the view is showing. `checked`: the code of the latest attempt of `taskIds` that passed its
   * Lean check, for a goal the run checked but did not get accepted. `failed`: the latest failed check of those tasks,
   * at 问为什么 when it can be asked, else at Lean's feedback. Without a matching step the steps are limited to the first task.
   */
  showStep(runId: string, target: 'checked' | 'failed', taskIds: readonly string[]) {
    if (this.run?.id !== runId || !taskIds.length) return;
    this.wanted = { runId, target, taskIds };
    this.render();
  }
  private settleWanted(run: WebRun, state: RunState) {
    const wanted = this.wanted;
    if (
      !wanted ||
      wanted.runId !== run.id ||
      !state.pages.loaded ||
      state.pages.pending ||
      state.pages.fetched_for !== this.mark(run)
    )
      return;
    this.wanted = undefined;
    state.mode = 'steps';
    const built = this.built(run, state);
    const index = built.reader.latest_attempt(wanted.taskIds, wanted.target === 'checked' ? 'passed' : 'failed', false);
    if (index === undefined) {
      state.task = wanted.taskIds[0]!;
      state.all = false;
      state.follow = false;
      return;
    }
    const key = built.keys[index]!,
      modes = this.modes(built.steps[index]!, run);
    const mode = (wanted.target === 'checked' ? (['code'] as const) : (['ask', 'feedback', 'code'] as const)).find(
      item => modes.includes(item),
    );
    if (mode) state.panel = { key, mode };
    queueMicrotask(() => {
      this.reveal(key);
      if (mode === 'ask')
        this.root?.querySelector<HTMLElement>('#trajectory-viewer [data-ask-question]')?.focus({ preventScroll: true });
    });
  }

  /**
   * The latest version of `taskIds` that passed its own Lean check and whose code was saved, as a new run's starting
   * point, reading the run's trajectory first when the view has not; undefined when none was saved.
   */
  async checkedContinuation(run: WebRun, taskIds: readonly string[]): Promise<WebContinuation | undefined> {
    const state = this.state(run.id);
    if (state.pages.pending) await state.pages.pending;
    if (!state.pages.loaded || state.pages.fetched_for !== this.mark(run)) await state.pages.fetch(this.mark(run));
    if (state.pages.error) throw new Error(state.pages.error);
    const built = this.built(run, state),
      names = new Map([...taskNames(run.observation?.inspection.tasks ?? []), ...built.names]);
    const index = built.reader.latest_attempt(taskIds, 'passed', true);
    const step = index === undefined ? undefined : built.steps[index];
    if (step?.kind !== 'attempt' || !step.ref) return;
    const version = step.ref.version;
    const taskVersion = step.ref?.check?.taskVersion;
    const label = `${names.get(step.taskId) ?? step.taskId} · ${t('第 {0} 次', step.number)}`;
    return {
      runId: run.id,
      taskId: version.taskId,
      commit: version.commit,
      label: label.slice(0, 200),
      ...(taskVersion ? { taskVersion } : {}),
    };
  }

  /** Scrolling up while the run goes on stops following the latest step; scrolling back to the bottom resumes it. */
  private watch(root: HTMLElement) {
    const viewport = root.closest<HTMLElement>('.detail-panel') ?? root;
    if (this.viewport === viewport) return;
    this.viewport = viewport;
    this.lastTop = viewport.scrollTop;
    viewport.addEventListener(
      'scroll',
      () => {
        const top = viewport.scrollTop,
          up = top < this.lastTop - 1;
        this.lastTop = top;
        const run = this.run;
        if (
          !run ||
          !live(run) ||
          !this.root ||
          !viewport.contains(this.root) ||
          this.overviewAction ||
          this.state(run.id).mode === 'roadmap'
        )
          return;
        const state = this.state(run.id),
          follow = atEnd(viewport) || (state.follow && !up);
        if (follow === state.follow) return;
        state.follow = follow;
        if (follow) state.pinned = undefined;
        this.render();
      },
      { passive: true },
    );
  }

  private state(id: string) {
    let state = this.states.get(id);
    if (state) {
      this.states.delete(id);
      this.states.set(id, state);
      return state;
    }
    const pages = createTrajectoryPages(window, id, emptyTrajectory(), this.api, errorText, change => {
      const run = this.run;
      if (run?.id !== id || this.states.get(id)?.pages !== pages) return;
      if (change === 'done' || change === 'wake') this.schedule(run);
      if (change !== 'wake') this.render();
    });
    state = {
      pages,
      get data() {
        return pages.data;
      },
      task: '',
      all: false,
      folded: true,
      open: new Map(),
      follow: true,
      seen: new Set(),
      mode: 'roadmap',
    };
    this.states.set(id, state);
    for (const [old, item] of this.states) {
      if (this.states.size <= limits.runs) break;
      item.pages.dispose();
      item.built?.reader.free();
      this.questions?.forget_run(old);
      this.states.delete(old);
    }
    return state;
  }

  /** What the server may have new for: a different mark than the last complete read means read again. */
  private mark(run: WebRun) {
    return `${run.status}\u0000${run.updatedAt}\u0000${run.events.at(-1)?.sequence ?? 0}\u0000${run.observation?.sequence ?? 0}`;
  }

  private schedule(run: WebRun) {
    const canRetry = !document.hidden && navigator.onLine && Boolean(this.root?.getClientRects().length);
    this.state(run.id).pages.schedule(this.mark(run), canRetry);
  }
  private render() {
    if (!this.root || !this.run) return;
    const state = this.state(this.run.id);
    this.settleWanted(this.run, state);
    renderSection(this.root, this.view(this.run, state));
    // While following, each new step brings the view to the bottom; a reader's own changes (opening a step) do not.
    const viewport = this.viewport,
      mark = this.root.querySelector<HTMLElement>('.trajectory-steps')?.dataset.latest;
    if (
      viewport &&
      !this.overviewAction &&
      state.mode === 'steps' &&
      live(this.run) &&
      state.follow &&
      !state.window &&
      mark &&
      mark !== state.pinned
    ) {
      state.pinned = mark;
      viewport.scrollTop = viewport.scrollHeight;
      this.lastTop = viewport.scrollTop;
    }
    this.cueSteps(state);
  }
  /**
   * The first steps drawn in a host cascade in; after that only steps new to the data move, and only for a reader
   * following a live run. Reading choices (detail, filters, folds, earlier steps) show steps in place. The step in
   * progress changes every moment and never counts as new; a run of attempts that only regrouped old ones does not either.
   */
  private cueSteps(state: RunState) {
    if (state.mode === 'roadmap' || this.overviewAction) return;
    const root = this.root!,
      run = this.run!,
      steps = [...root.querySelectorAll<HTMLElement>('.trajectory-step[data-step]')];
    const keys = new Set(steps.filter(step => step.dataset.kind !== 'live').map(step => step.dataset.step!));
    const before = this.drawn,
      data = state.built?.key;
    const first = !before || before.root !== root || before.run !== run.id || !before.keys.size;
    this.drawn = { root, run: run.id, keys, data };
    if (!keys.size) return;
    if (first) {
      revealSteps(root, steps, this.viewport, false);
      return;
    }
    if (!live(run) || !state.follow || state.window || data === before.data) return;
    const fresh = steps
      .slice(-20)
      .filter(
        step =>
          step.dataset.kind !== 'live' &&
          !before.keys.has(step.dataset.step!) &&
          [...step.querySelectorAll<HTMLElement>('.trajectory-step[data-step]')].every(
            inner => !before.keys.has(inner.dataset.step!),
          ),
      );
    const outer = fresh.filter(step => !fresh.some(other => other !== step && other.contains(step)));
    if (outer.length) revealSteps(root, outer, this.viewport, true);
  }

  /** Steps are rebuilt only when the data, the run's status or its live Agents change. */
  private built(run: WebRun, state: RunState): Built {
    const live =
      run.status === 'running'
        ? (run.observation?.inspection.workers ?? []).map(worker => ({
            id: worker.id,
            phase: worker.phase,
            task: worker.task,
          }))
        : [];
    const key = JSON.stringify([
      state.data.instance,
      state.data.revision,
      state.data.cursor,
      run.status,
      run.createdAt,
      run.finishedAt,
      live,
    ]);
    if (state.built?.key === key) return state.built;
    const steps = buildTrajectory({
      data: state.data,
      status: run.status,
      createdAt: run.createdAt,
      finishedAt: run.finishedAt,
      live,
    });
    const reader = createTrajectoryReading(steps);
    const built = {
      key,
      steps,
      keys: reader.keys(),
      order: reader.tasks(),
      names: trajectoryTaskNames(state.data),
      reader,
    };
    state.built?.reader.free();
    state.built = built;
    return state.built;
  }

  private view(run: WebRun, state: RunState) {
    const retry = () => {
      state.pages.reset();
      this.update(this.root, this.run, this.overviewAction);
    };
    const simple = detailLevel() === 'simple';
    const heading = (summary?: string, showTitle = true) => (
      <div
        class={`trajectory-heading${showTitle ? '' : ' trajectory-heading-actions'}`}
        dangerouslySetInnerHTML={{ __html: trajectoryHeadingMarkup(state.mode, simple, showTitle, summary, t) }}
        onClick={event => {
          const button = (event.target as Element).closest('button');
          const mode = button?.dataset.trajectoryView;
          const level = button?.dataset.trajectoryDetail;
          if (mode === 'roadmap' || mode === 'steps') {
            state.mode = mode;
            state.panel = undefined;
            state.pinned = undefined;
            this.render();
          } else if (level === 'simple' || level === 'full') {
            setDetailLevel(level);
          }
        }}
      />
    );
    const failure = state.pages.error && (
      <p class="trajectory-error" role="status">
        {t('读取失败：{0}', state.pages.error)}
        {state.pages.retry_at === undefined && !state.pages.pending && (
          <button type="button" class="text-button" data-focus-key="trajectory-retry" onClick={retry}>
            {t('重试')}
          </button>
        )}
      </p>
    );
    if (!state.pages.loaded)
      return (
        <section class="trajectory" aria-busy={!state.pages.error}>
          {!this.overviewAction && heading()}
          {failure || <StepsLoading />}
        </section>
      );

    const built = this.built(run, state),
      names = workerNames(
        state.data.context.workers.length ? state.data.context.workers : run.observation?.inspection.workers,
      );
    // The latest observation names tasks the fetched plans do not reach yet, such as the one an Agent just took.
    const tasks = new Map([...taskNames(run.observation?.inspection.tasks ?? []), ...built.names]),
      order = built.order;
    if (state.task && !order.includes(state.task)) state.task = '';
    const items: Item[] = built.steps.map((step, index) => ({ step, key: built.keys[index]!, index })),
      span = state.window;
    const picked = Array.from(built.reader.select(simple, state.task, span?.start, span?.end), index => items[index]!);
    const hidden = state.all || span ? 0 : Math.max(0, picked.length - limits.recent),
      shown = picked.slice(hidden);
    const started = time(run.createdAt),
      finished = time(run.finishedAt);
    const proofs = built.reader.submitted_proofs;
    const lastProofIndex = built.reader.last_proof;
    const lastProof = lastProofIndex === undefined ? undefined : built.steps[lastProofIndex];
    const readableCount = built.reader.readable_count(simple);
    // Token use is per task; it is shown once, on the task's latest attempt.
    const usage = new Map<string, number>();
    if (!simple) {
      const tokens = new Map(
        (run.observation?.inspection.tasks ?? []).map(task => [task.id, totalTokens(task.usage)] as const),
      );
      const done = new Set<string>();
      for (const { step, key } of [...items].reverse())
        if (step.kind === 'attempt' && !done.has(step.taskId)) {
          done.add(step.taskId);
          const value = tokens.get(step.taskId);
          if (value !== undefined) usage.set(key, value);
        }
    }
    const ctx = {
      run,
      state,
      names,
      tasks,
      lastProof,
      proofs,
      candidate: Boolean(run.result?.proof || run.artifact?.source),
      simple,
      usage,
    };
    const runTokens = simple
      ? undefined
      : totalTokens(run.observation?.inspection.usage as Record<string, number> | undefined);
    const summary = [
      Number.isFinite(finished - started)
        ? t('{0} 步 · 用时 {1}', readableCount, readableDuration(finished - started))
        : t('{0} 步', readableCount),
      runTokens !== undefined ? t('Token {0}', tokenText(runTokens)) : '',
    ]
      .filter(Boolean)
      .join(' · ');
    // What the bottom of the list is: a new step, or a change in who is working, moves a following view down.
    const counted = picked.filter(item => item.step.kind !== 'live'),
      tail = shown.at(-1)?.step;
    // New is any step not on the list while it was followed: a later attempt can take the place of a failed one.
    if (!live(run) || state.follow)
      state.seen = new Set(items.filter(item => item.step.kind !== 'live').map(item => item.key));
    const unseen = counted.filter(item => !state.seen.has(item.key)).length;
    const latest = `${counted.at(-1)?.key ?? ''}\u0000${counted.length}\u0000${tail?.kind === 'live' ? `${tail.workers.map(item => `${item.id}/${item.phase}/${item.task ?? ''}`).join(',')}/${run.events.at(-1)?.sequence ?? ''}` : ''}`;
    const origin = time(run.createdAt),
      now = built.steps.at(-1);
    // The tasks an Agent is on right now: their runs of attempts stay open.
    const working = new Set(now?.kind === 'live' ? now.workers.flatMap(item => (item.task ? [item.task] : [])) : []);
    // The account waits for a complete read made after the run ended, so it never counts a run still being read.
    const settled =
      !live(run) &&
      !state.pages.pending &&
      !state.pages.error &&
      state.pages.fetched_for?.startsWith(`${run.status}\u0000`);
    if (state.mode === 'roadmap' || this.overviewAction) {
      const model = buildResearchRoadmap({
        data: state.data,
        steps: built.steps,
        status: run.status,
        tasks,
        taskDetails: run.observation?.inspection.tasks,
        originalSource: run.source,
      });
      const selected = model.nodes.find(node => node.id === state.mapNode);
      const selectedTask =
        selected?.taskId && run.observation?.inspection.tasks.find(task => task.id === selected.taskId);
      const details = (selected?.stepIndexes ?? [])
        .map(index => items[index])
        .filter((item): item is Item => Boolean(item));
      const route = this.overviewAction
        ? undefined
        : recordedSolutionRoute({
            id: run.id,
            data: state.data,
            steps: built.steps,
            status: run.status,
            taskDetails: run.observation?.inspection.tasks,
            originalSource: run.source,
            problem: run.observation?.inspection.problem,
            proofRoutes: run.observation?.plan?.proofRoutes,
            coverage: run.observation?.coverage,
            roadmap: model,
          });
      if (route && state.mapNode && route.nodes.some(node => node.id === state.mapNode)) route.initial = state.mapNode;
      return (
        <div class="trajectory-layout" data-mode="roadmap" data-viewer-host>
          <section class="trajectory trajectory-roadmap">
            {!this.overviewAction && heading(undefined, !route)}
            {failure}
            {route ? (
              <SolutionRouteGraph
                key={run.id}
                model={route}
                compact
                onSelect={id => {
                  state.mapNode = id;
                  state.panel = undefined;
                  this.render();
                }}
                onOpen={target => {
                  if (target.startsWith('task:')) {
                    this.showNode(run.id, target);
                    return;
                  }
                  const match = /^step:(\d+)$/u.exec(target),
                    index = match ? Number(match[1]) : -1;
                  const step = built.steps[index],
                    key = built.keys[index];
                  if (!step || !key) return;
                  state.open.set(key, true);
                  const modes = this.modes(step, run),
                    mode = modes.includes('code') ? 'code' : modes[0];
                  if (mode) {
                    state.panel = { key, mode };
                    this.render();
                  } else this.reveal(key);
                }}
              />
            ) : (
              <ResearchRoadmap
                key={run.id}
                model={model}
                names={names}
                selected={selected?.id}
                onSelect={id => this.overviewAction?.(id)}
              />
            )}
            {!this.overviewAction && selected && (
              <section class="roadmap-detail" aria-label={t('节点详情')}>
                <header>
                  <div>
                    <span>{t('节点详情')}</span>
                    <h4>{selected.theoremName ?? selected.title}</h4>
                  </div>
                  <button
                    type="button"
                    class="icon-button"
                    aria-label={t('关闭节点详情')}
                    onClick={() => {
                      state.mapNode = undefined;
                      state.panel = undefined;
                      this.render();
                    }}
                  >
                    <Icon name="x" />
                  </button>
                </header>
                {selected.kind === 'task' && (selected.statement || selected.type || selected.objective) && (
                  <div class="roadmap-detail-summary">
                    {selected.statement && <p>{localizeText(selected.statement)}</p>}
                    {selected.type && <code class="roadmap-node-type">{selected.type}</code>}
                    {selected.objective && selected.objective !== selected.statement && (
                      <p>{localizeText(selected.objective)}</p>
                    )}
                  </div>
                )}
                {selectedTask && (
                  <div class="roadmap-detail-actions">
                    <button type="button" class="button" data-action="show-task-source" data-task-id={selectedTask.id}>
                      <Icon name="file-code-2" />
                      {t('Lean 源码')}
                    </button>
                    <button type="button" class="button" data-action="inspect-task" data-task-id={selectedTask.id}>
                      <Icon name="list-tree" />
                      {t('任务详情')}
                    </button>
                    <button
                      type="button"
                      class="button"
                      data-action="show-statement-review"
                      data-task-id={selectedTask.id}
                    >
                      <Icon name="languages" />
                      {t('原意与 Lean')}
                    </button>
                    {run.status === 'running' && this.own?.allowed(run) && (
                      <button type="button" class="button" data-action="guide-task" data-task-id={selectedTask.id}>
                        <Icon name="message-square" />
                        {t('指导此任务')}
                      </button>
                    )}
                  </div>
                )}
                {details.length > 0 ? (
                  <ol class="trajectory-steps">
                    {details.map(item => this.step({ ...ctx, key: item.key, index: item.index }, item.step))}
                  </ol>
                ) : (
                  <p class="trajectory-note">{selected.detail || t('这个节点还没有检查记录。')}</p>
                )}
              </section>
            )}
          </section>
          {!this.overviewAction && this.viewer({ ...ctx, key: '', index: -1 }, built)}
        </div>
      );
    }
    return (
      <div class="trajectory-layout" data-viewer-host>
        <section class="trajectory">
          {heading(summary)}
          {!simple && this.overview(run, state, items, names, tasks)}
          {(order.length > 1 || span) && (
            <div
              class="trajectory-filters"
              dangerouslySetInnerHTML={{
                __html: trajectoryFilterMarkup(
                  JSON.stringify({
                    tasks: order.map(id => [id, tasks.get(id) ?? id]),
                    selected: state.task,
                    window: span && [elapsed(span.start - origin), elapsed(span.end - origin)],
                  }),
                  t,
                ),
              }}
              onChange={event => {
                if (!(event.target instanceof HTMLSelectElement)) return;
                state.task = event.target.value;
                state.all = false;
                this.render();
              }}
              onClick={event => {
                if ((event.target as Element).closest('[data-focus-key="trajectory-window-clear"]'))
                  this.setWindow(undefined);
              }}
            />
          )}
          {failure}
          {hidden > 0 && (
            <button
              type="button"
              class="text-button trajectory-earlier"
              data-focus-key="trajectory-earlier"
              onClick={() => {
                state.all = true;
                this.render();
                this.root?.querySelector<HTMLElement>('.trajectory-step')?.focus({ preventScroll: true });
              }}
            >
              {t('显示更早的 {0} 步', hidden)}
            </button>
          )}
          {!hidden && Object.values(state.data.dropped).some(Boolean) && (
            <p class="trajectory-note">{t('这次运行很长，最早的一部分记录超出保留范围，没有显示。')}</p>
          )}
          {shown.length ? (
            <ol class="trajectory-steps" data-latest={latest}>
              {simple
                ? shown.map(item => this.step({ ...ctx, key: item.key, index: item.index }, item.step))
                : retryRuns(shown).map(run =>
                    run.length > 1
                      ? this.retries(ctx, run, working)
                      : this.step({ ...ctx, key: run[0]!.key, index: run[0]!.index }, run[0]!.step),
                  )}
            </ol>
          ) : (
            <p class="trajectory-empty">
              {span
                ? t('这段时间里没有步骤。')
                : live(run)
                  ? t('还没有可显示的步骤，Agent 开始工作后会出现在这里。')
                  : t('这次运行没有记录到解题步骤。')}
            </p>
          )}
          {settled && (
            <Tally
              run={run}
              steps={built.steps}
              data={state.data}
              names={names}
              tasks={tasks}
              order={order}
              simple={simple}
            />
          )}
          {live(run) && !state.follow && shown.length > 0 && (
            <button
              type="button"
              class="trajectory-latest"
              data-focus-key="trajectory-latest"
              onClick={() => this.latest()}
            >
              <Icon name="arrow-down" />
              {unseen ? t('回到最新 · 新增 {0} 步', unseen) : t('回到最新')}
            </button>
          )}
        </section>
        {this.viewer({ ...ctx, key: '', index: -1 }, built)}
      </div>
    );
  }
  private step(ctx: Ctx, step: TrajectoryStep) {
    const tone = stepTone(step),
      content = this.content(ctx, step);
    const at = Number.isFinite(step.at) ? new Date(step.at) : undefined,
      origin = time(ctx.run.createdAt);
    // Settled steps fold to their title line; running and failed ones stay open. The reader's own choice wins.
    // Inside a run of attempts only the last stays open by default, and only while it has not passed.
    const unsettled = !settledStep(step) && (!ctx.retry || ctx.retry.latest);
    const foldable = Boolean(content.body),
      open = !foldable || (ctx.state.open.get(ctx.key) ?? unsettled),
      body = `trajectory-body-${ctx.index}`;
    const title = (
      <>
        {content.title}
        {content.meta?.filter(Boolean).map((item, index) => (
          <span key={index} class="trajectory-meta">
            {item}
          </span>
        ))}
        {content.badge && <span class={`badge ${toneClass(content.badge[1])}`}>{content.badge[0]}</span>}
        {!open && toneText[tone] && <span class="sr-only">{toneText[tone]}</span>}
      </>
    );
    return (
      <li
        key={ctx.key}
        class="trajectory-step"
        data-kind={step.kind}
        data-tone={tone}
        data-step={ctx.key}
        data-open={foldable ? String(open) : undefined}
        tabIndex={-1}
      >
        <Marker step={step} tone={tone} />
        <div class="trajectory-main">
          <div class="trajectory-line">
            <h4>
              {foldable ? (
                <button
                  type="button"
                  class="trajectory-fold"
                  aria-expanded={open}
                  aria-controls={open ? body : undefined}
                  data-focus-key={`${ctx.key}-fold`}
                  onClick={() => this.fold(ctx.key, !open)}
                >
                  {title}
                  <Icon name="chevron-right" />
                </button>
              ) : (
                title
              )}
            </h4>
            {at && step.kind !== 'live' && (
              <time dateTime={at.toISOString()} title={clockTime(at.toISOString())}>
                {elapsed(step.at - origin)}
              </time>
            )}
          </div>
          {open && foldable && (
            <div class="trajectory-body" id={body}>
              {content.body}
            </div>
          )}
        </div>
      </li>
    );
  }
  /**
   * 详细: a task's consecutive attempts as one line, 「zero_add · 第 1–3 次 · 第 3 次通过」, opening to each attempt. The run
   * folds once its last attempt passed, unless an Agent is on the task again; the reader's own choice wins.
   */
  private retries(ctx: Omit<Ctx, 'key' | 'index'>, run: readonly Item[], working: ReadonlySet<string>) {
    const last = run.at(-1)!,
      step = last.step as StepOf<'attempt'>,
      first = run[0]!.step as StepOf<'attempt'>,
      tone = stepTone(step);
    const key = `retry-${run[0]!.key}`,
      body = `trajectory-body-retry-${run[0]!.index}`;
    const open = ctx.state.open.get(key) ?? (!settledStep(step) || (working.has(step.taskId) && live(ctx.run)));
    const workers = new Set(run.map(item => (item.step as StepOf<'attempt'>).workerId));
    const worker =
      !ctx.simple && workers.size === 1 && step.workerId ? (ctx.names.get(step.workerId) ?? step.workerId) : '';
    const span = first.number === 1 ? t('试了 {0} 次', run.length) : t('第 {0}–{1} 次', first.number, step.number);
    const result =
      step.outcome === 'passed'
        ? t('第 {0} 次通过', step.number)
        : step.outcome === 'conditional'
          ? t('第 {0} 次有条件通过', step.number)
          : step.outcome === 'running'
            ? t('第 {0} 次检查中', step.number)
            : run.every(item => (item.step as StepOf<'attempt'>).outcome === 'failed')
              ? t('都没通过')
              : t('第 {0} 次没通过', step.number);
    const badge: Content['badge'] = step.integrated
      ? [t('已集成'), 'passed']
      : step.reused
        ? [t('沿用上次检查'), 'muted']
        : undefined;
    const at = Number.isFinite(step.at) ? new Date(step.at) : undefined,
      origin = time(ctx.run.createdAt);
    const title = (
      <>
        <code class="trajectory-task">{ctx.tasks.get(step.taskId) ?? step.taskId}</code>
        {[worker, span, result].filter(Boolean).map((item, index) => (
          <span key={index} class="trajectory-meta">
            {item}
          </span>
        ))}
        {badge && <span class={`badge ${toneClass(badge[1])}`}>{badge[0]}</span>}
        {!open && toneText[tone] && <span class="sr-only">{toneText[tone]}</span>}
      </>
    );
    return (
      <li
        key={key}
        class="trajectory-step"
        data-kind="retries"
        data-tone={tone}
        data-step={key}
        data-open={String(open)}
        data-retries={run.length}
        tabIndex={-1}
      >
        <Marker step={step} tone={tone} />
        <div class="trajectory-main">
          <div class="trajectory-line">
            <h4>
              <button
                type="button"
                class="trajectory-fold"
                aria-expanded={open}
                aria-controls={open ? body : undefined}
                data-focus-key={`${key}-fold`}
                onClick={() => this.fold(key, !open)}
              >
                {title}
                <Icon name="chevron-right" />
              </button>
            </h4>
            {at && (
              <time dateTime={at.toISOString()} title={clockTime(at.toISOString())}>
                {elapsed(step.at - origin)}
              </time>
            )}
          </div>
          {open && (
            <ol class="trajectory-steps trajectory-retries" id={body}>
              {run.map(item =>
                this.step({ ...ctx, key: item.key, index: item.index, retry: { latest: item === last } }, item.step),
              )}
            </ol>
          )}
        </div>
      </li>
    );
  }
  private fold(key: string, open: boolean) {
    if (!this.run) return;
    const map = this.state(this.run.id).open;
    map.delete(key);
    map.set(key, open);
    for (const old of map.keys()) {
      if (map.size <= limits.folds) break;
      map.delete(old);
    }
    this.render();
  }
  /** 回到最新: follow the run again from its latest step. */
  private latest() {
    if (!this.run) return;
    const state = this.state(this.run.id);
    state.follow = true;
    state.pinned = undefined;
    state.window = undefined;
    this.render();
    this.root
      ?.querySelector<HTMLElement>('.trajectory-steps>.trajectory-step:last-child')
      ?.focus({ preventScroll: true });
  }
  private setWindow(window?: { start: number; end: number }) {
    if (!this.run) return;
    const state = this.state(this.run.id);
    state.window = window;
    state.pinned = undefined;
    this.render();
  }
  /** Shows one step (from the time overview): clears what hides it, opens it and brings it into view. */
  private reveal(key: string) {
    if (!this.run) return;
    const state = this.state(this.run.id),
      built = state.built;
    if (!built) return;
    const index = built.keys.indexOf(key),
      step = built.steps[index];
    if (!step) return;
    state.mode = 'steps';
    if (state.window && (step.at < state.window.start || step.at > state.window.end)) state.window = undefined;
    if (!built.reader.matches_task(index, state.task)) state.task = '';
    state.all = true;
    state.follow = false;
    state.open.set(key, true);
    // In 详细 the step may sit inside its task's run of attempts, which opens with it.
    if (detailLevel() === 'full') {
      const run = retryRuns(built.steps.map((item, index) => ({ step: item, key: built.keys[index]! }))).find(
        items => items.length > 1 && items.some(item => item.key === key),
      );
      if (run) state.open.set(`retry-${run[0]!.key}`, true);
    }
    this.render();
    const item = this.root?.querySelector<HTMLElement>(`.trajectory-step[data-step="${CSS.escape(key)}"]`);
    item?.scrollIntoView({ block: 'center' });
    item?.focus({ preventScroll: true });
  }

  private content(ctx: Ctx, step: TrajectoryStep): Content {
    const saved = step.kind === 'attempt' || step.kind === 'proof' ? step.ref : undefined;
    const version = saved?.version;
    const checkedVersion =
      saved?.check?.taskVersion ??
      (version &&
        ctx.run.observation?.checks.find(
          check =>
            check.taskId === version.taskId &&
            check.commit === version.commit &&
            saved?.check?.receiptIds.includes(check.id),
        )?.taskVersion);
    const latest = step.kind === 'live' ? ctx.run.events.at(-1) : undefined;
    const at = latest && time(latest.at);
    const used = ctx.usage.get(ctx.key);
    const modes = this.modes(step, ctx.run);
    const content = trajectoryStepContent(
      JSON.stringify(step),
      JSON.stringify({
        runId: ctx.run.id,
        live: live(ctx.run),
        key: ctx.key,
        simple: ctx.simple,
        retry: !!ctx.retry,
        proofs: ctx.proofs,
        finalSource: ctx.lastProof === step && ctx.candidate,
        own: version?.source !== undefined && !!this.own?.allowed(ctx.run),
        checkedVersion,
        usage: used === undefined ? undefined : t('Token {0}', tokenText(used)),
        lead: ctx.state.data.context.workers.find(item => item.role === 'lead')?.id,
        tone: stepTone(step),
        names: Object.fromEntries(ctx.names),
        tasks: Object.fromEntries(ctx.tasks),
        modes,
        openMode: ctx.state.panel?.key === ctx.key ? ctx.state.panel.mode : undefined,
        endLabel: step.kind === 'end' ? stoppedLabel(ctx.run) : undefined,
        goals: step.kind === 'end' ? summarizeGoals(ctx.run)?.goals : undefined,
        latest: latest && {
          message: readableMessage(latest, ctx.names),
          at: latest.at,
          clock: Number.isFinite(at) ? clockTime(latest.at) : '',
          elapsed: Number.isFinite(at) ? elapsed(at! - time(ctx.run.createdAt)) : '',
        },
      }),
      t,
      localizeText,
      event => readableMessage(event, ctx.names),
      workerPhaseLabel,
    );
    return {
      title: content.code ? <code class="trajectory-task">{content.title}</code> : content.title,
      meta: content.meta,
      badge: content.badge ?? undefined,
      body: content.body ? (
        <div
          class="trajectory-step-detail"
          dangerouslySetInnerHTML={{ __html: content.body }}
          onClick={event => {
            const button = (event.target as Element | null)?.closest<HTMLButtonElement>('button');
            if (!button) return;
            const mode = button.dataset.trajectoryMode as Mode | undefined;
            if (mode && modes.includes(mode)) {
              const panel = ctx.state.panel;
              ctx.state.panel = panel?.key === ctx.key && panel.mode === mode ? undefined : { key: ctx.key, mode };
              this.render();
            } else if (button.hasAttribute('data-trajectory-continue') && content.continuation) {
              this.own?.start(ctx.run, { ...content.continuation, label: content.continuation.label.slice(0, 200) });
            }
          }}
        />
      ) : undefined,
    };
  }

  private modes(step: TrajectoryStep, run: WebRun): Mode[] {
    if (step.kind === 'delivery')
      return step.delivery.finding && step.delivery.finding !== step.delivery.summary ? ['finding'] : [];
    if (step.kind !== 'attempt' && step.kind !== 'proof') return [];
    const version = step.ref?.version,
      saved = version?.source !== undefined,
      failed = Boolean(version) && step.outcome === 'failed';
    return [
      saved && 'code',
      saved && step.kind === 'attempt' && step.previous?.version.source !== undefined && 'diff',
      failed && 'feedback',
      failed && step.ref?.check?.receiptIds[0] && this.asks(run) && 'ask',
    ].filter((mode): mode is Mode => Boolean(mode));
  }
  private asks(run: WebRun) {
    return Boolean(this.own?.explain && this.own.allowed(run));
  }

  /** The open step's code, comparison, feedback or full report, beside the steps or over them on a narrow screen. */
  private viewer(base: Ctx, built: Built) {
    const state = base.state,
      panel = state.panel;
    if (!panel) return null;
    const index = built.keys.indexOf(panel.key),
      step = built.steps[index],
      modes = step ? this.modes(step, base.run) : [];
    if (!step || !modes.length) {
      state.panel = undefined;
      return null;
    }
    if (!modes.includes(panel.mode)) panel.mode = modes[0]!;
    const ctx = { ...base, key: panel.key, index },
      origin = time(base.run.createdAt);
    const close = () => {
      state.panel = undefined;
      this.render();
      const opener =
        this.root?.querySelector<HTMLElement>(`[data-focus-key="${CSS.escape(`${panel.key}-${panel.mode}`)}"]`) ??
        this.root?.querySelector<HTMLElement>(`.trajectory-step[data-step="${CSS.escape(panel.key)}"]`) ??
        this.root?.querySelector<HTMLElement>('[data-solution-open]');
      opener?.focus({ preventScroll: true });
    };
    const select = (mode: Mode) => () => {
      state.panel = { key: panel.key, mode };
      this.render();
    };
    let title: ComponentChildren, subtitle: string, body: ComponentChildren;
    if (step.kind === 'delivery') {
      title = trajectoryDeliveryTitle(step.delivery.kind, t);
      subtitle = [
        step.delivery.taskId ? (base.tasks.get(step.delivery.taskId) ?? step.delivery.taskId) : '',
        elapsed(step.at - origin),
      ]
        .filter(Boolean)
        .join(' · ');
      body = <p class="trajectory-finding">{step.delivery.finding}</p>;
    } else if (step.kind === 'attempt' || step.kind === 'proof') {
      const ref = step.ref!;
      title =
        step.kind === 'attempt' ? (
          <code class="trajectory-task">{base.tasks.get(step.taskId) ?? step.taskId}</code>
        ) : step.assembled ? (
          t('组装完整证明')
        ) : (
          t('完整证明')
        );
      subtitle = [
        step.kind === 'attempt' ? t('第 {0} 次', step.number) : '',
        trajectoryOutcomeText(step.outcome, step.ref?.check?.headline, t),
        elapsed(step.at - origin),
      ]
        .filter(Boolean)
        .join(' · ');
      // A failed step's code carries Lean's messages under their lines.
      const failed = step.outcome === 'failed' ? (step.ref?.check?.receiptIds ?? []) : undefined;
      body =
        panel.mode === 'code'
          ? this.code(ctx, ref, step.kind === 'attempt' ? step.taskId : undefined, failed)
          : panel.mode === 'diff' && step.kind === 'attempt' && step.previous
            ? this.diff(ctx, step.previous, ref)
            : panel.mode === 'ask'
              ? this.ask(ctx, ref)
              : this.feedback(ctx, ref, ref.check?.receiptIds ?? [], modes.includes('ask'));
    } else return null;
    return (
      <SideViewer
        id="trajectory-viewer"
        title={title}
        subtitle={subtitle}
        focusKey={`trajectory-viewer-${panel.key}`}
        onClose={close}
        modes={modes.map(mode => ({
          id: mode,
          label: modeLabels[mode],
          current: mode === panel.mode,
          select: select(mode),
        }))}
      >
        <div class="trajectory-panel">{body}</div>
      </SideViewer>
    );
  }

  /**
   * 详细 only: one lane per Agent with its attempts as blocks at their real times. Dragging across the lanes keeps only
   * the steps in that stretch; clicking a block opens its step; the keyboard moves between blocks and picks one's stretch.
   */
  private overview(
    run: WebRun,
    state: RunState,
    items: readonly Item[],
    names: Map<string, string>,
    tasks: Map<string, string>,
  ) {
    const workers = (
      state.data.context.workers.length ? state.data.context.workers : (run.observation?.inspection.workers ?? [])
    ).map(worker => worker.id);
    return (
      <TrajectoryTimeline
        key={run.id}
        input={{
          items,
          events: state.data.events,
          run: { createdAt: run.createdAt, finishedAt: run.finishedAt, status: run.status },
          order: workers,
          names: [...names],
          tasks: [...tasks],
          now: Date.now(),
          laneLimit: limits.lane,
        }}
        window={state.window}
        cursor={state.cursor}
        onAction={(...action) => {
          if (action[0] === 'window') this.setWindow({ start: action[1], end: action[2] });
          else if (action[0] === 'clear') this.setWindow(undefined);
          else if (action[0] === 'reveal') this.reveal(action[1]);
          else state.cursor = [action[1], action[2]];
        }}
      />
    );
  }

  private pending(ctx: Ctx, loaded: Exclude<LoadedVersion, { status: 'ready' }>, ref: TrajectoryRef) {
    const error = loaded.status === 'failed' ? loaded.error : undefined;
    return (
      <div
        class="trajectory-source"
        dangerouslySetInnerHTML={{ __html: trajectorySourcePending(error, ctx.key, t) }}
        onClick={event => {
          if ((event.target as Element).closest('[data-source-retry]')) {
            ctx.state.pages.retry_version(ref);
            this.render();
          }
        }}
      />
    );
  }

  /** The saved source highlights failed checks and lets readers of an active run quote a source line. */
  private code(ctx: Ctx, ref: TrajectoryRef, taskId?: string, failed?: readonly string[]) {
    const loaded = ctx.state.pages.version_detail(ref);
    if (loaded.status !== 'ready') return this.pending(ctx, loaded, ref);
    const { source, checks } = loaded.detail,
      guiding = Boolean(this.guide) && ctx.run.status === 'running',
      key = JSON.stringify([ctx.key, detailKey(ref), guiding, failed]);
    if (ctx.state.code?.key !== key || ctx.state.code.detail !== loaded.detail) {
      ctx.state.code = {
        key,
        detail: loaded.detail,
        html: trajectorySourceCode(source?.source, source?.file ?? '', checks, failed, guiding, ctx.key, t),
      };
    }
    return (
      <div
        class="trajectory-source"
        dangerouslySetInnerHTML={{ __html: ctx.state.code.html }}
        onClick={event => {
          const button = (event.target as Element).closest<HTMLButtonElement>('button');
          if (!button) return;
          if (button.hasAttribute('data-marks-feedback')) {
            this.showFeedback();
          } else if (button.dataset.marksLine) {
            this.jump(Number(button.dataset.marksLine));
          } else if (source && guiding && button.dataset.line) {
            const line = Number(button.dataset.line);
            const text = event.currentTarget
              .querySelector<HTMLElement>('.trajectory-code-text [data-line="' + line + '"]')
              ?.textContent?.trim();
            if (text)
              this.guide?.(
                ctx.run,
                t('{0} 第 {1} 行：{2}', source.file, line, text.length > 200 ? text.slice(0, 200) + '…' : text),
                taskId,
              );
          }
        }}
        onKeyDown={event => {
          const button = event.target as HTMLElement;
          if (!button.matches('.trajectory-gutter button')) return;
          const step =
            event.key === 'ArrowDown'
              ? 'nextElementSibling'
              : event.key === 'ArrowUp'
                ? 'previousElementSibling'
                : undefined;
          if (!step) return;
          let next = button[step];
          while (next && !(next instanceof HTMLButtonElement)) next = next[step];
          if (!(next instanceof HTMLElement)) return;
          event.preventDefault();
          button.tabIndex = -1;
          next.tabIndex = 0;
          next.focus();
        }}
      />
    );
  }

  /** Brings a line of the open code into view, its messages in focus. */
  private jump(line: number) {
    const viewer = this.root?.querySelector<HTMLElement>('#trajectory-viewer'),
      target = viewer?.querySelector<HTMLElement>(`.trajectory-code-text [data-line="${line}"]`);
    if (!viewer || !target) return;
    const box = target.closest<HTMLElement>('.trajectory-code'),
      scroller = target.closest<HTMLElement>('.side-viewer-body');
    if (box) box.scrollLeft = 0;
    // The code scrolls inside the viewer's body, or inside its own box when the body does not.
    for (const area of [box, scroller])
      if (area && area.scrollHeight > area.clientHeight + 1) {
        area.scrollTop += target.getBoundingClientRect().top - area.getBoundingClientRect().top - area.clientHeight / 3;
      }
    const focus =
      target.nextElementSibling instanceof HTMLElement && target.nextElementSibling.dataset.marks
        ? target.nextElementSibling
        : box;
    focus?.focus({ preventScroll: true });
  }
  /** From Lean's output to its line in the open step's code. */
  private showLine(line: number) {
    if (!this.run) return;
    const state = this.state(this.run.id);
    if (!state.panel) return;
    state.panel = { key: state.panel.key, mode: 'code' };
    this.render();
    this.jump(line);
  }
  private showFeedback() {
    if (!this.run) return;
    const state = this.state(this.run.id);
    if (!state.panel) return;
    state.panel = { key: state.panel.key, mode: 'feedback' };
    this.render();
  }

  private diff(ctx: Ctx, before: TrajectoryRef, after: TrajectoryRef) {
    const old = ctx.state.pages.version_detail(before),
      current = ctx.state.pages.version_detail(after);
    if (old.status !== 'ready') return this.pending(ctx, old, before);
    if (current.status !== 'ready') return this.pending(ctx, current, after);
    const a = old.detail.source,
      b = current.detail.source,
      key = JSON.stringify([
        ctx.key,
        detailKey(before),
        detailKey(after),
        a?.sourceDigest,
        b?.sourceDigest,
        ctx.state.folded,
      ]);
    if (ctx.state.comparison?.key !== key) {
      ctx.state.comparison = { key, html: trajectorySourceDiff(a?.source, b?.source, ctx.state.folded, ctx.key, t) };
    }
    return (
      <div
        class="trajectory-source"
        dangerouslySetInnerHTML={{ __html: ctx.state.comparison.html }}
        onChange={event => {
          const input = event.target;
          if (!(input instanceof HTMLInputElement) || !input.hasAttribute('data-source-fold')) return;
          ctx.state.folded = input.checked;
          this.render();
        }}
      />
    );
  }

  /** Saved compiler output links back to the checked source lines. */
  private feedback(ctx: Ctx, ref: TrajectoryRef, ids: readonly string[], askable = false) {
    const loaded = ctx.state.pages.version_detail(ref);
    if (loaded.status !== 'ready') return this.pending(ctx, loaded, ref);
    const { source, checks } = loaded.detail;
    return (
      <div
        class="trajectory-source"
        dangerouslySetInnerHTML={{
          __html: trajectorySourceFeedback(source?.source, source?.file, checks, ids, askable, ctx.key, t),
        }}
        onClick={event => {
          const button = (event.target as Element).closest<HTMLButtonElement>('button');
          if (!button) return;
          if (button.dataset.locationLine) this.showLine(Number(button.dataset.locationLine));
          else if (button.hasAttribute('data-trajectory-ask-hint')) this.openAsk(ctx);
        }}
      />
    );
  }

  /** Switches the open failed step to 问为什么, with the question box in focus. */
  private openAsk(ctx: Ctx) {
    ctx.state.panel = { key: ctx.key, mode: 'ask' };
    this.render();
    this.root?.querySelector<HTMLElement>('#trajectory-viewer [data-ask-question]')?.focus({ preventScroll: true });
  }
  /**
   * Questions about a failed check, answered by the run's own model through its provider: each is a call the reader
   * pays for, outside the run's budget, and the run never sees it. The thread stays on this page until it is left;
   * each question carries the last few answers with it.
   */
  private ask(ctx: Ctx, ref: TrajectoryRef) {
    const questions = (this.questions ??= createTrajectoryQuestions(
      t('这一步为什么没通过？应该怎么改？'),
      t('请填写这个服务商的 API Key'),
      errorText,
      webExplainLimits.turns,
    ));
    return (
      <AskPanel
        run={ctx.run}
        reference={ref}
        focusKey={ctx.key}
        index={ctx.index}
        questions={questions}
        explain={this.own!.explain!}
      />
    );
  }
}
