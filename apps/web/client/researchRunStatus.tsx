import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchProblem, ResearchProblemRunState } from '../researchProblemTypes';
import { loadLeanSource } from './sourceText';

type Card = { update(state: string): void; free(): void };
type Runtime = {
  ResearchRunStatus: new (root: HTMLElement, english: boolean, openRoute: () => void, reviewPlan: () => void) => Card;
};
type Actions = { openRoute(): void; reviewPlan(): void };

export function ProblemRunStatus({ problem, ...actions }: { problem: ResearchProblem } & Actions) {
  return problem.runState ? <RunStatus state={problem.runState} {...actions} /> : null;
}

function RunStatus(props: { state: ResearchProblemRunState } & Actions) {
  const root = useRef<HTMLElement>(null);
  const mounted = useRef<Card>();
  const latest = useRef(props);
  latest.current = props;
  useLayoutEffect(() => {
    const element = root.current;
    if (!element) return;
    let active = true;
    void loadLeanSource().then(runtime => {
      if (!runtime || !active) return;
      const { ResearchRunStatus } = runtime as typeof runtime & Runtime;
      const card = new ResearchRunStatus(
        element,
        locale === 'en',
        () => latest.current.openRoute(),
        () => latest.current.reviewPlan(),
      );
      mounted.current = card;
      card.update(JSON.stringify(latest.current.state));
    });
    return () => {
      active = false;
      mounted.current?.free();
      mounted.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    mounted.current?.update(JSON.stringify(props.state));
  }, [props.state]);
  return <section ref={root} />;
}
