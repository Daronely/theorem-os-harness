import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { t } from '../../i18n';
import { DecisionSummary, usePreviousDecisionPlan } from '../decisionSummary';
import type { ChatThreadProps } from './ChatWorkspace';

type Props = Pick<ChatThreadProps, 'run' | 'planDecision' | 'onArtifact' | 'onGuidance'> & { simple: boolean };
type View = {
  update(run: Props['run'], decision: Props['planDecision'], canGuide: boolean): void;
  free(): void;
};
type Runtime = {
  show_chat_plan_decision(run: Props['run'], decision: Props['planDecision'], simple: boolean): boolean;
  ChatPlanDecisionView: new (root: HTMLElement, translate: typeof t) => View;
};
let runtime: Runtime | undefined;

export function setChatPlanDecisionRuntime(module: Runtime) {
  runtime = module;
}

export function PlanDecision(props: Props) {
  const previousPlan = usePreviousDecisionPlan(props.run?.observation?.plan, props.run?.id ?? '');
  return runtime?.show_chat_plan_decision(props.run, props.planDecision, props.simple) ? (
    <PlanDecisionCard {...props} previousPlan={previousPlan} runtime={runtime} />
  ) : null;
}

function PlanDecisionCard({
  run,
  planDecision,
  onArtifact,
  onGuidance,
  previousPlan,
  runtime: module,
}: Props & { previousPlan: ReturnType<typeof usePreviousDecisionPlan>; runtime: Runtime }) {
  const root = useRef<HTMLElement>(null);
  const view = useRef<View>();
  const summary = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const node = root.current!;
    view.current = new module.ChatPlanDecisionView(node, t);
    const slot = node.querySelector<HTMLElement>('[data-chat-plan-summary]')!;
    summary.current = slot;
    return () => {
      render(null, slot);
      view.current?.free();
      view.current = undefined;
      summary.current = null;
    };
  }, [module]);
  useLayoutEffect(() => {
    view.current?.update(run, planDecision, !!onGuidance);
    const plan = run?.observation?.plan;
    if (summary.current) {
      render(
        plan ? (
          <DecisionSummary
            plan={plan}
            previousPlan={previousPlan}
            expectedVersion={planDecision?.approval ? run.observation?.inspection.planApproval?.planVersion : undefined}
            onOpenTask={taskId => onArtifact('roadmap', { taskId })}
          />
        ) : null,
        summary.current,
      );
    }
  }, [run, planDecision, onGuidance, previousPlan, onArtifact]);
  return (
    <section
      ref={root}
      class="chat-decision"
      data-chat-plan-decision
      aria-labelledby="chat-plan-decision-heading"
      onClick={event => {
        const button = (event.target as Element | null)?.closest<HTMLButtonElement>('button');
        if (!button || button.disabled) return;
        if (button.hasAttribute('data-chat-review-plan')) planDecision?.onReview();
        else if (button.hasAttribute('data-chat-edit-plan')) planDecision?.onEdit?.();
        else if (button.hasAttribute('data-research-guidance')) onGuidance?.();
        else if (button.hasAttribute('data-chat-approve-plan')) planDecision?.onApprove();
        else if (button.hasAttribute('data-chat-check-plan-approval')) planDecision?.approval?.onCheck?.();
        else if (button.hasAttribute('data-chat-review-current-plan')) planDecision?.approval?.onReviewCurrent?.();
      }}
    />
  );
}
