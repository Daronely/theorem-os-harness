import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { formalizationNextStep, formalizationPhaseText, formalizationReasonText } from '../../formalizationReasons';
import type { WebFormalization } from '../../formalizationTypes';
import { t } from '../../i18n';
import { Rich } from '../richText';
import { ChatMessageContent } from './ChatMessageContent';
import type { ChatThreadProps } from './ChatWorkspace';

type View = {
  update(
    item: WebFormalization,
    starting: boolean,
    canEdit: boolean,
    renderMathematics: (node: HTMLElement, text: string) => void,
    renderAssumptions: (node: HTMLElement, assumptions: readonly string[]) => void,
  ): void;
  free(): void;
};

type Runtime = {
  show_chat_statement_decision(item: WebFormalization | undefined, hasRun: boolean): boolean;
  ChatStatementDecisionView: new (root: HTMLElement, translate: typeof t) => View;
  render_chat_formalization_failure(
    item: WebFormalization,
    code: string,
    stage: string,
    reason: string,
    nextStep: string,
    translate: typeof t,
  ): string;
};

let runtime: Runtime | undefined;
export function setChatStatementDecisionRuntime(module: Runtime) {
  runtime = module;
}

export function hasStatementDecision(item: WebFormalization | undefined, hasRun: boolean) {
  return runtime?.show_chat_statement_decision(item, hasRun) ?? false;
}

export function StatementDecision(
  props: Pick<
    ChatThreadProps,
    'onArtifact' | 'onEditProblem' | 'onConfirmStatement' | 'onStartResearch' | 'startingResearch'
  > & {
    item: WebFormalization;
  },
) {
  const root = useRef<HTMLElement>(null);
  const view = useRef<View>();
  useLayoutEffect(() => {
    const node = root.current;
    if (!node || !runtime) return;
    view.current = new runtime.ChatStatementDecisionView(node, t);
    return () => {
      node
        .querySelectorAll('.chat-decision-mathematics, .chat-decision-assumptions')
        .forEach(part => render(null, part));
      view.current?.free();
      view.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    view.current?.update(
      props.item,
      !!props.startingResearch,
      !!props.onEditProblem,
      (node, text) => render(<ChatMessageContent text={text} />, node),
      (node, assumptions) =>
        render(
          assumptions.map((text, index) => (
            <li key={index} translate={false}>
              <Rich text={text} />
            </li>
          )),
          node,
        ),
    );
  }, [props.item, props.startingResearch, !!props.onEditProblem]);
  return (
    <section
      ref={root}
      class="chat-decision"
      data-chat-statement-decision
      aria-labelledby="chat-statement-decision-heading"
      onClick={event => {
        const button = (event.target as Element | null)?.closest<HTMLButtonElement>('[data-statement-action]');
        if (!button || button.disabled) return;
        switch (button.dataset.statementAction) {
          case 'original':
            props.onArtifact('original');
            break;
          case 'edit':
            props.onEditProblem?.();
            break;
          case 'confirm':
            props.onConfirmStatement?.();
            break;
          case 'continue':
            props.onStartResearch?.();
        }
      }}
    />
  );
}

export function FormalizationFailure({
  item,
  code,
  onOriginal,
}: {
  item: WebFormalization;
  code: string;
  onOriginal(): void;
}) {
  if (!runtime) return null;
  return (
    <div
      class="chat-task-failure"
      data-formalization-failure
      onClick={event => {
        if ((event.target as Element | null)?.closest('[data-research-artifact=original]')) onOriginal();
      }}
      dangerouslySetInnerHTML={{
        __html: runtime.render_chat_formalization_failure(
          item,
          code,
          formalizationPhaseText(item.progress?.phase),
          formalizationReasonText(code),
          formalizationNextStep(code),
          t,
        ),
      }}
    />
  );
}
