import { render } from 'preact';
import { memo } from 'preact/compat';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { t } from '../../i18n';
import { MathFormula } from './MathFormula';

type View = {
  update(text: string): void;
  update_code(text: string, language: string, label: string | undefined, preview: boolean): void;
  free(): void;
};
type Runtime = {
  ChatMessageView: new (
    root: HTMLElement,
    translate: typeof t,
    formula: (
      host: HTMLElement,
      source: string,
      fallback: string,
      suffix: string,
      display: boolean,
      complete: boolean,
    ) => () => void,
  ) => View;
};
let runtime: Runtime | undefined;

export function setChatMessageRuntime(module: Runtime) {
  runtime = module;
}

function createView(root: HTMLElement, readingArea?: Element) {
  if (!runtime) throw new Error('The chat message renderer is unavailable');
  return new runtime.ChatMessageView(root, t, (host, source, fallback, suffix, display, complete) => {
    render(
      <MathFormula
        source={source}
        fallback={fallback}
        display={display}
        complete={complete}
        suffix={suffix}
        className={'chat-math' + (display ? ' chat-math-display' : '')}
        readingArea={readingArea}
      />,
      host,
    );
    return () => render(null, host);
  });
}

function useChatView(readingArea?: Element) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<View>();
  useLayoutEffect(() => {
    const mounted = (view.current = createView(host.current!, readingArea));
    return () => {
      view.current = undefined;
      mounted.free();
      host.current?.replaceChildren();
    };
  }, [readingArea]);
  return { host, view };
}

/** Display-only: the conversation retains the original Markdown throughout streaming. */
export const ChatMessageContent = memo(function ChatMessageContent({
  text,
  readingArea,
}: {
  text: string;
  readingArea?: Element;
}) {
  const { host, view } = useChatView(readingArea);
  useLayoutEffect(() => view.current!.update(text), [text, readingArea]);
  return <div ref={host} class="chat-message-content" data-chat-markdown translate={false} />;
});

export function ChatCodeBlock({
  text,
  language = '',
  label,
  preview = true,
}: {
  text: string;
  language?: string;
  label?: string;
  preview?: boolean;
}) {
  const { host, view } = useChatView();
  useLayoutEffect(() => view.current!.update_code(text, language, label, preview), [text, language, label, preview]);
  return <div ref={host} />;
}
