import { render } from 'preact';
import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import type { WebRun } from '../shared';
import type { WebFormalization } from '../formalizationTypes';
import type { WebConversationSummary } from '../conversationTypes';
import type { ResearchOverviewData } from '../researchOverviewTypes';
import {
  acceptedTitle,
  acceptedVerdict,
  failureGuide,
  isAcceptedRun,
  resultDescription,
  runProgress,
  stoppedLabel,
} from '../presentation';
import { summarizeGoals, summarizeStuck } from '../report';
import type { WebApi } from './collaborationUi';
import { locale } from '../i18n';
import { Rich, RichProse } from './richText';
import type { ResearchOverviewCard } from './researchOverviewModel';
import { problemEntryHref } from './researchProblemNavigation';
import type { ResearchPersonalProblem } from '../researchPersonalTypes';
import { PersonalNextNote, PersonalProblemControl, personalProblemUrl } from './researchPersonal';
import { errorText } from './researchShared';

export type ResearchOverviewProps = {
  owner: string;
  runs: readonly WebRun[];
  conversations: readonly WebConversationSummary[];
  formalizations: readonly WebFormalization[];
  request: WebApi;
  onOpenRun(id: string): void;
  onOpenConversation(id: string): void;
};
const tx = (zh: string, en: string) => (locale === 'en' ? en : zh);
const runLabel = (run: WebRun) =>
  isAcceptedRun(run)
    ? acceptedTitle(run)
    : run.status === 'running'
      ? runProgress(run).phaseLabel
      : run.status === 'queued'
        ? tx('排队中', 'Queued')
        : run.status === 'cancelled'
          ? tx('已取消', 'Cancelled')
          : run.status === 'error'
            ? tx('运行错误', 'Run error')
            : stoppedLabel(run);
function progress(run: WebRun): string {
  if (isAcceptedRun(run)) return acceptedVerdict(run).meaning ?? '';
  const goals = summarizeGoals(run),
    stuck = summarizeStuck(run)?.tasks[0],
    guide = failureGuide(run);
  const count = goals
    ? tx(
        `${goals.proved + goals.checked}/${goals.goals.length + goals.omitted} 个目标已有证明或检查结果`,
        `${goals.proved + goals.checked}/${goals.goals.length + goals.omitted} goals have a proof or check result`,
      )
    : '';
  const blocker = stuck
    ? `${stuck.theorem || stuck.id}${tx('：', ': ')}${stuck.failure || stuck.blockers[0] || stuck.feedback || stuck.status}`
    : guide?.title;
  return [count, blocker || resultDescription(run)].filter(Boolean).join(' · ');
}

type Snapshot = {
  research?: ResearchOverviewData;
  personal: readonly ResearchPersonalProblem[];
  loading: boolean;
  error: string;
  personalError: string;
};

type Reader = {
  set_active(runs: readonly WebRun[], formalizations: readonly WebFormalization[]): void;
  saved(item: ResearchPersonalProblem): void;
  retry(): void;
  free(): void;
};

type MountKind = 'inline' | 'prose' | 'personalNote' | 'personalControl' | 'clear';

type Panel = {
  update(
    input: Pick<ResearchOverviewProps, 'runs' | 'conversations' | 'formalizations'> & {
      research?: Snapshot['research'];
    },
    snapshot: Snapshot,
  ): void;
  dispose(): void;
  free(): void;
};

type Runtime = {
  ResearchOverviewReader: new (
    request: (url: string, signal: AbortSignal) => Promise<unknown>,
    receive: (
      research: Snapshot['research'],
      personal: Snapshot['personal'],
      loading: boolean,
      error: string,
      personalError: string,
    ) => void,
  ) => Reader;
  ResearchOverviewPanel: new (
    root: Element,
    english: boolean,
    helpers: {
      runLabel: typeof runLabel;
      progress: typeof progress;
      meaning(run: WebRun): string | undefined;
      problemEntryHref: typeof problemEntryHref;
      openRun(id: string): void;
      openChat(id: string): void;
      retry(): void;
      mount(
        slot: Element,
        kind: MountKind,
        value?: string | ResearchPersonalProblem,
        card?: ResearchOverviewCard,
      ): void;
    },
    messages: (url: string, signal: AbortSignal) => Promise<unknown>,
  ) => Panel;
};

let runtime: Runtime | undefined;

export function setResearchOverviewViewRuntime(value: Runtime) {
  runtime = value;
}

export function ResearchOverview(props: ResearchOverviewProps) {
  const host = useRef<HTMLElement>(null);
  const panel = useRef<Panel>();
  const reader = useRef<Reader>();
  const current = useRef(props);
  current.current = props;
  const [snapshot, setSnapshot] = useState<Snapshot>({
    personal: [],
    loading: true,
    error: '',
    personalError: '',
  });

  useLayoutEffect(() => {
    if (!runtime || !host.current) return;
    const mounted = new runtime.ResearchOverviewReader(
      async (url, signal) => {
        try {
          return await props.request(url, { signal });
        } catch (cause) {
          if (cause instanceof Error) throw cause.message;
          throw url === '/api/research/overview'
            ? tx('研究项目暂时无法读取。', 'Research projects could not be loaded.')
            : tx('个人题目整理暂时无法读取。', 'Your problem organization could not be loaded.');
        }
      },
      (research, personal, loading, error, personalError) =>
        setSnapshot({ research, personal, loading, error, personalError }),
    );
    reader.current = mounted;
    const view = new runtime.ResearchOverviewPanel(
      host.current,
      locale === 'en',
      {
        runLabel,
        progress,
        meaning: run => acceptedVerdict(run).meaning,
        problemEntryHref,
        openRun: id => current.current.onOpenRun(id),
        openChat: id => current.current.onOpenConversation(id),
        retry: () => mounted.retry(),
        mount: (slot, kind, value, card) => {
          if (kind === 'inline' || kind === 'prose') {
            const text = typeof value === 'string' ? value : '';
            render(kind === 'inline' ? <Rich text={text} /> : <RichProse text={text} />, slot);
            return;
          }
          const item = typeof value === 'object' && value !== null ? value : undefined;
          if (kind === 'personalNote') {
            render(<PersonalNextNote item={item} />, slot);
            return;
          }
          if (kind === 'personalControl' && card) {
            const target = card.project
              ? card.project.permissions.member
                ? { projectId: card.project.id }
                : undefined
              : card.runs[0]
                ? { runId: card.runs[0].id }
                : undefined;
            if (target) {
              render(
                <PersonalProblemControl
                  key={personalProblemUrl(target)}
                  owner={props.owner}
                  target={target}
                  item={item}
                  onSaved={saved => mounted.saved(saved)}
                  compact
                  request={props.request}
                />,
                slot,
              );
              return;
            }
          }
          render(null, slot);
        },
      },
      async (url, signal) => {
        try {
          return await props.request(url, { signal });
        } catch (cause) {
          throw errorText(cause);
        }
      },
    );
    panel.current = view;
    return () => {
      view.dispose();
      view.free();
      mounted.free();
      panel.current = undefined;
      reader.current = undefined;
    };
  }, [props.owner, props.request]);

  useLayoutEffect(() => {
    reader.current?.set_active(props.runs, props.formalizations);
  }, [props.owner, props.request, props.runs, props.formalizations]);

  useLayoutEffect(() => {
    const { runs, conversations, formalizations } = props;
    panel.current?.update({ runs, conversations, formalizations, research: snapshot.research }, snapshot);
  }, [props.owner, props.request, props.runs, props.conversations, props.formalizations, snapshot]);

  return <section ref={host} />;
}
