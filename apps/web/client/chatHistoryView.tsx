import { render } from 'preact';
import { locale, t } from '../i18n';
import { Rich } from './richText';

type Action = 'open' | 'retry' | 'records' | 'rename' | 'delete' | 'deleteRecord';
type View = { update(snapshot: string): void; clear(): void };
type Runtime = {
  ChatHistoryView: new (
    root: HTMLElement,
    translate: typeof t,
    action: (action: Action, id: string, title: string) => void | Promise<void>,
    rich: (root: HTMLElement, text: string, inline: boolean) => void,
    locale: string,
  ) => View;
};
let runtime: Runtime | undefined;

export function setChatHistoryViewRuntime(module: Runtime) {
  runtime = module;
}
export function chatHistoryView(
  root: HTMLElement,
  action: (action: Action, id: string, title: string) => void | Promise<void>,
) {
  if (!runtime) throw new Error('The chat history view is unavailable');
  return new runtime.ChatHistoryView(
    root,
    t,
    action,
    (root, text, inline) => render(<Rich text={text} inline={inline} />, root),
    locale === 'en' ? 'en-US' : 'zh-CN',
  );
}
