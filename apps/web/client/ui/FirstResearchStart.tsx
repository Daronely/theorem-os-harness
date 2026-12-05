import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import type { WebQuotaView } from '../../shared';
import { locale } from '../../i18n';
import type { FirstResearchBudget } from '../firstResearchModel';
import { ResearchStartCost, type ResearchStartCostProps } from '../researchStartCost';

type View = {
  cost_slot(): HTMLElement;
  update(
    budgets: FirstResearchBudget,
    guided: boolean,
    locked: boolean,
    quota: WebQuotaView | undefined,
    hasCost: boolean,
  ): void;
  free(): void;
};
type Runtime = {
  FirstResearchStartView: new (root: HTMLDetailsElement, english: boolean, onAdjust: () => void) => View;
};
let runtime: Runtime | undefined;
export function setFirstResearchStartRuntime(module: Runtime) {
  runtime = module;
}

export function FirstResearchStart(props: {
  participation: 'guided' | 'automatic';
  budgets: FirstResearchBudget;
  locked: boolean;
  quota?: WebQuotaView;
  cost?: Omit<ResearchStartCostProps, 'stages'>;
  onAdjust(): void;
}) {
  const root = useRef<HTMLDetailsElement>(null);
  const view = useRef<View>();
  const adjust = useRef(props.onAdjust);
  adjust.current = props.onAdjust;
  useLayoutEffect(() => {
    if (!root.current || !runtime) return;
    const mounted = new runtime.FirstResearchStartView(root.current, locale === 'en', () => adjust.current());
    view.current = mounted;
    return () => {
      render(null, mounted.cost_slot());
      mounted.free();
      view.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    const mounted = view.current;
    if (!mounted) return;
    const { budgets, participation, locked, quota, cost } = props;
    mounted.update(budgets, participation === 'guided', locked, quota, Boolean(cost));
    render(
      cost ? (
        <ResearchStartCost
          key={`${cost.owner}:${cost.providerId}:${cost.model}`}
          {...cost}
          locked={locked}
          stages={[
            { kind: 'formalization', tokens: budgets.maxTotalTokens },
            { kind: 'proof', tokens: budgets.research.maxTotalTokens },
          ]}
        />
      ) : null,
      mounted.cost_slot(),
    );
  });
  return <details ref={root} />;
}
