import { render, type ComponentChildren } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale, t } from '../../i18n';
import { formatTokens } from '../../presentation';
import { chatProofStatusRuntime, type ChatProofStatus, type ProofActionGroup } from '../chatProofStatus';
import type { SolveProcess } from '../solveProcess';
import type { ChatThreadProps } from './ChatWorkspace';

export function liveProofWorkspace(process?: SolveProcess) {
  return !!process && (chatProofStatusRuntime()?.chat_proof_activity(process) ?? false);
}

export function ProofStatusCard({
  status,
  metadata,
  failure,
  onStop,
}: {
  status: ChatProofStatus;
  metadata: ComponentChildren;
  failure: ComponentChildren;
  onStop?: () => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const view = useRef<InstanceType<NonNullable<ReturnType<typeof chatProofStatusRuntime>>['ChatProofStatusView']>>();
  const slots = useRef<[HTMLElement, HTMLElement]>();
  useLayoutEffect(() => {
    const node = root.current;
    const runtime = chatProofStatusRuntime();
    if (!node || !runtime) return;
    view.current = new runtime.ChatProofStatusView(node, t);
    const meta = node.querySelector<HTMLElement>('[data-chat-status-meta-slot]')!;
    const failure = node.querySelector<HTMLElement>('[data-chat-status-failure-slot]')!;
    slots.current = [meta, failure];
    return () => {
      render(null, meta);
      render(null, failure);
      view.current?.free();
      view.current = undefined;
      slots.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    view.current?.update(status, !!onStop);
    if (!slots.current) return;
    render(metadata, slots.current[0]);
    render(failure, slots.current[1]);
  });
  return (
    <div
      ref={root}
      onClick={event => {
        if ((event.target as Element | null)?.closest('[data-research-stop]')) onStop?.();
      }}
    />
  );
}

export function ProofMetadata({
  process,
  live,
  onArtifact,
  onStop,
}: {
  process: SolveProcess;
  live: boolean;
  onArtifact: ChatThreadProps['onArtifact'];
  onStop?: () => void;
}) {
  const root = useRef<HTMLParagraphElement>(null);
  const view = useRef<InstanceType<NonNullable<ReturnType<typeof chatProofStatusRuntime>>['ChatProofMetaView']>>();
  useLayoutEffect(() => {
    const node = root.current;
    const runtime = chatProofStatusRuntime();
    if (!node || !runtime) return;
    view.current = new runtime.ChatProofMetaView(node, t);
    return () => {
      view.current?.free();
      view.current = undefined;
    };
  }, []);
  useLayoutEffect(() => {
    const tokens = process.tokens === undefined ? undefined : t('Token {0}', formatTokens(process.tokens));
    view.current?.update(process, tokens, live, !!onStop);
  });
  return (
    <p
      ref={root}
      onClick={event => {
        const button = (event.target as Element | null)?.closest('button');
        if (button?.matches('[data-research-artifact=live]')) onArtifact('live');
        else if (button?.hasAttribute('data-research-stop')) onStop?.();
      }}
    />
  );
}

export function ProofActions({
  kind,
  status,
  props,
}: {
  kind: ProofActionGroup;
  status: ChatProofStatus;
  props: ChatThreadProps;
}) {
  const runtime = chatProofStatusRuntime();
  const html = runtime?.chat_proof_actions(kind, status, props, locale === 'en', t);
  return html && runtime ? <ProofActionRow kind={kind} html={html} props={props} runtime={runtime} /> : null;
}

function ProofActionRow({
  kind,
  html,
  props,
  runtime,
}: {
  kind: ProofActionGroup;
  html: string;
  props: ChatThreadProps;
  runtime: NonNullable<ReturnType<typeof chatProofStatusRuntime>>;
}) {
  const root = useRef<HTMLDivElement>(null);
  const view = useRef<InstanceType<typeof runtime.ChatProofActionsView>>();
  useLayoutEffect(() => {
    view.current = new runtime.ChatProofActionsView(root.current!);
    return () => {
      view.current?.free();
      view.current = undefined;
    };
  }, [runtime]);
  useLayoutEffect(() => view.current?.draw(html), [html, runtime]);
  return (
    <div
      ref={root}
      class={
        kind === 'plan'
          ? 'chat-plan-progress'
          : kind === 'reports'
            ? 'chat-result-more-actions'
            : 'research-conversation-artifacts'
      }
      role={kind === 'details' ? 'group' : undefined}
      aria-label={kind === 'details' ? t('结果') : undefined}
      data-chat-plan-progress={kind === 'plan' ? '' : undefined}
      onClick={event => {
        const button = (event.target as Element | null)?.closest<HTMLButtonElement>('button');
        if (!button || button.disabled) return;
        if (button.hasAttribute('data-chat-share')) props.onShare?.();
        else if (button.hasAttribute('data-chat-edit-problem')) props.onEditProblem?.();
        else if (button.hasAttribute('data-chat-open-live-plan')) props.onOpenLivePlan?.();
        else {
          const artifact = button.dataset.researchArtifact;
          if (artifact === 'roadmap' || artifact === 'source' || artifact === 'original' || artifact === 'result') {
            props.onArtifact(artifact);
          }
        }
      }}
    />
  );
}
