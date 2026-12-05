import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import type { WebGuidanceRecord } from '../../collaboration';
import type { WebConversationMessage } from '../../conversationTypes';
import { localizeText, t } from '../../i18n';
import { GuidanceOutcome } from '../guidanceOutcome';
import { findRunGuidanceFeedback } from '../guidanceOutcomeModel';
import type { ChatThreadProps } from './ChatWorkspace';

type View = {
  update(
    guidance: WebConversationMessage['guidance'],
    canRecover: boolean,
    canWithdraw: boolean,
    withdrawing: boolean,
    withdrawalNote?: string,
    followupError?: string,
  ): boolean;
  free(): void;
};
type Runtime = {
  ChatGuidanceReceiptView: new (root: HTMLElement, translate: typeof t, localize: typeof localizeText) => View;
};
let runtime: Runtime | undefined;

export function setChatGuidanceReceiptRuntime(module: Runtime) {
  runtime = module;
}

export function GuidanceReceipt({
  message,
  onGuidanceReceipt,
  onWithdraw,
  withdrawing,
  withdrawalNote,
  feedback,
  record,
  onOpenRunTask,
}: {
  message: WebConversationMessage;
  onGuidanceReceipt?: ChatThreadProps['onGuidanceReceipt'];
  onWithdraw?: ChatThreadProps['onWithdrawGuidance'];
  withdrawing?: boolean;
  withdrawalNote?: string;
  feedback?: ChatThreadProps['guidanceFeedback'];
  record?: WebGuidanceRecord;
  onOpenRunTask?: (task: { id: string; version: string }) => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const view = useRef<View>();
  const outcome = useRef<HTMLElement | null>(null);
  const guidance = message.guidance!;
  useLayoutEffect(() => {
    const node = root.current;
    if (!runtime || !node) return;
    view.current = new runtime.ChatGuidanceReceiptView(node, t, localizeText);
    const slot = node.querySelector<HTMLElement>('[data-guidance-outcome-slot]')!;
    outcome.current = slot;
    return () => {
      render(null, slot);
      view.current?.free();
      view.current = undefined;
      outcome.current = null;
    };
  }, []);
  useLayoutEffect(() => {
    const showOutcome = view.current?.update(
      guidance,
      !!onGuidanceReceipt,
      !!onWithdraw,
      !!withdrawing,
      withdrawalNote,
      feedback?.error,
    );
    if (!outcome.current) return;
    render(
      showOutcome ? (
        <GuidanceOutcome
          guidance={record}
          onOpenRunTask={onOpenRunTask}
          feedback={findRunGuidanceFeedback(feedback?.records ?? [], {
            runId: guidance.runId,
            requestId: guidance.input.id,
          })}
        />
      ) : null,
      outcome.current,
    );
  }, [guidance, onGuidanceReceipt, onWithdraw, withdrawing, withdrawalNote, feedback, record, onOpenRunTask]);
  return (
    <div
      ref={root}
      class="chat-guidance-receipt"
      role="status"
      onClick={event => {
        const button = (event.target as Element | null)?.closest<HTMLButtonElement>('button');
        if (!button || button.disabled || button.hidden) return;
        if (button.hasAttribute('data-chat-guidance-withdraw')) onWithdraw?.(message);
        else if (button.hasAttribute('data-chat-guidance-recover')) onGuidanceReceipt?.(message);
        else if (button.hasAttribute('data-guidance-followup-retry')) feedback?.onRetry();
      }}
    />
  );
}
