import { translator } from '../i18n';
import type { WebExplanationDocument } from '../shared';
import type { SolutionRoute } from '../solutionRoute';

export type ExplanationRouteDocument = Pick<
  WebExplanationDocument,
  'target' | 'language' | 'overview' | 'sections' | 'metrics'
> & {
  axioms?: readonly string[];
  route?: WebExplanationDocument['route'];
  library?: WebExplanationDocument['library'];
  problem?: Pick<NonNullable<WebExplanationDocument['problem']>, 'original'> &
    Partial<Pick<NonNullable<WebExplanationDocument['problem']>, 'correspondences'>>;
};

type Build = (document: string, proof: string, id: string, labels: ReturnType<typeof translator>) => string;
let build: Build | undefined;
let loading: Promise<void> | undefined;

export function loadExplanationSolutionRoute(path = '/browser/workbench.js'): Promise<void> {
  if (build) return Promise.resolve();
  return (loading ??= import(path)
    .then(async (module: { default(): Promise<unknown>; build_explanation_solution_route: Build }) => {
      await module.default();
      build = module.build_explanation_solution_route;
    })
    .catch(error => {
      loading = undefined;
      throw error;
    }));
}

/** The explanation must already be approved and bound to the proof by the reader. */
export function explanationSolutionRoute(
  document: ExplanationRouteDocument,
  proof: string,
  id = `explanation:${document.target}`,
): SolutionRoute {
  if (!build) throw new Error('The explanation route runtime is unavailable');
  return JSON.parse(build(JSON.stringify(document), proof, id, translator(document.language)));
}
