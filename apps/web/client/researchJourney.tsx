import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import type { ResearchJourneyEvolution } from '../researchJourneyTypes';
import type { ResearchBriefTask } from '../researchWorkspaceTypes';
import { locale, t } from '../i18n';
import { ErrorBox, tx } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';
import './researchJourney.css';

type JourneyAttemptSelection = { runId: string; projectId?: string; href: string };
type JourneyFocus = JourneyAttemptSelection & { task: ResearchBriefTask };
type Props = {
  runId: string;
  projectId?: string;
  focusedTask?: { id: string; version: string; commit?: string };
  onTaskSelection?(value: JourneyFocus): void;
  onAttemptSelection?(value: JourneyAttemptSelection): void;
  frozen?: ResearchJourneyEvolution['selected'];
};
type Journey = { update(input: string): void; free(): void };
type Runtime = {
  ResearchJourneyView: new (
    host: HTMLElement,
    english: boolean,
    transport: NativeTransport,
    run: string,
    project: string | undefined,
    translate: typeof t,
    onAttempt: (value: JourneyAttemptSelection) => void,
    onTask: (value: JourneyFocus) => void,
  ) => Journey;
};

export function ResearchJourneyView(props: Props) {
  const host = useRef<HTMLElement>(null);
  const view = useRef<Journey>();
  const latest = useRef(props);
  const [failed, setFailed] = useState(false);
  latest.current = props;
  const { runId, projectId, focusedTask, frozen } = props;
  const selection = (value: Props) => JSON.stringify({ focused: value.focusedTask, frozen: value.frozen });
  useLayoutEffect(() => {
    const root = host.current;
    if (!root) return;
    let active = true;
    setFailed(false);
    void loadLeanSource()
      .then(runtime => {
        if (!active) return;
        if (!runtime) throw new Error('Research runtime unavailable');
        const { ResearchJourneyView } = runtime as typeof runtime & Runtime;
        view.current = new ResearchJourneyView(
          root,
          locale === 'en',
          researchTransport(),
          runId,
          projectId,
          t,
          value => latest.current.onAttemptSelection?.(value),
          value => latest.current.onTaskSelection?.(value),
        );
        view.current.update(selection(latest.current));
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
      view.current?.free();
      view.current = undefined;
    };
  }, [runId, projectId]);
  useLayoutEffect(() => {
    view.current?.update(selection(latest.current));
  }, [focusedTask, frozen]);
  return (
    <section ref={host} id="research-journey" class="research-panel">
      {failed && (
        <ErrorBox
          message={tx('无法加载全局研究图。请刷新页面。', 'Could not load the research journey. Reload the page.')}
        />
      )}
    </section>
  );
}
