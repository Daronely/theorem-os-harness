import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchProblem } from '../researchProblemTypes';
import type { ResearchBrief } from '../researchWorkspaceTypes';
import type { SolutionRoute } from '../solutionRoute';
import { researchTransport, type NativeTransport } from './researchTransport';

type Comparison = {
  update(current: string, selected: string, project: string): void;
  free(): void;
};
type Runtime = {
  build_problem_solution_route(brief: string, english: boolean): string;
  ResearchProblemComparison: new (
    root: HTMLElement,
    english: boolean,
    task: string,
    transport: NativeTransport,
    choose: (id: string) => void,
    chooseTask: (id: string) => void,
  ) => Comparison;
};

let native: Runtime;
export function setResearchProblemRoutes(runtime: Runtime) {
  native = runtime;
}

export function problemSolutionRoute(brief: ResearchBrief, language: 'zh' | 'en'): SolutionRoute {
  return JSON.parse(native.build_problem_solution_route(JSON.stringify(brief), language === 'en'));
}

export function ProblemComparison(props: {
  problem: ResearchProblem;
  run: string;
  comparison: string;
  task: string;
  choose(id: string): void;
  onTask(id: string): void;
}) {
  const { problem, run, comparison } = props;
  const root = useRef<HTMLDivElement>(null);
  const view = useRef<Comparison>();
  const current = useRef(props);
  current.current = props;
  const project = problem.project?.id ?? '';
  useLayoutEffect(() => {
    if (!root.current) return;
    view.current = new native.ResearchProblemComparison(
      root.current,
      locale === 'en',
      current.current.task,
      researchTransport(),
      id => current.current.choose(id),
      id => current.current.onTask(id),
    );
    return () => {
      view.current?.free();
      view.current = undefined;
    };
  }, [run]);
  useLayoutEffect(() => {
    view.current?.update(JSON.stringify(problem.brief), comparison, project);
  }, [run, problem.brief, comparison, project]);
  return <div ref={root} />;
}
