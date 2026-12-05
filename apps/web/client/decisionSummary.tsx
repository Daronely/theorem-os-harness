import { useLayoutEffect, useRef } from 'preact/hooks';
import type { WebPlan } from '../collaboration';
import { locale } from '../i18n';
import {
  planDecisionSummaryRuntime,
  type PlanSummaryView,
  type ViewedDecisionPlans,
  type DecisionSummaryProps,
} from './decisionSummaryModel';

export function usePreviousDecisionPlan(plan: WebPlan | null | undefined, scope: string): WebPlan | undefined {
  const viewed = useRef<ViewedDecisionPlans>();
  const runtime = planDecisionSummaryRuntime();
  if (!viewed.current && runtime) viewed.current = new runtime.ViewedDecisionPlans();
  useLayoutEffect(
    () => () => {
      viewed.current?.free();
      viewed.current = undefined;
    },
    [],
  );
  return viewed.current?.view(plan, scope);
}

export function DecisionSummary(props: DecisionSummaryProps) {
  const root = useRef<HTMLDivElement>(null);
  const view = useRef<PlanSummaryView>();
  const onOpenTask = useRef(props.onOpenTask);
  onOpenTask.current = props.onOpenTask;
  const runtime = planDecisionSummaryRuntime();
  useLayoutEffect(() => {
    if (!runtime || !root.current) return;
    const instance = new runtime.PlanDecisionSummaryView(root.current, locale === 'en', task =>
      onOpenTask.current?.(task),
    );
    view.current = instance;
    return () => {
      instance.free();
      view.current = undefined;
    };
  }, [runtime]);
  useLayoutEffect(() => {
    const { onOpenTask, ...summary } = props;
    view.current?.update(summary, !!onOpenTask);
  });
  return <div ref={root} class="decision-summary-mount" />;
}
