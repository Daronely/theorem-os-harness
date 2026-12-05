import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { WorkspaceRecordsView } from './workspaceRecords';
import { stamp, type ResearchContext } from './researchShared';
import { requestWorkspaceRead } from './workspaceRead';
import { Rich, RichProse } from './richText';

type Runtime = {
  WorkspaceSearchPanel: new (
    root: Element,
    english: boolean,
    request: (url: string, signal: AbortSignal) => Promise<unknown>,
    mount: (node: Element, kind: 'history' | 'prose' | 'inline' | 'clear', value: string) => void,
    date: typeof stamp,
  ) => { free(): void };
};

let runtime: Runtime | undefined;

export function setWorkspaceSearchRuntime(value: Runtime) {
  runtime = value;
}

export function WorkspaceSearch({ context }: { context: ResearchContext }) {
  const host = useRef<HTMLDivElement>(null);
  const current = useRef(context);
  current.current = context;
  useLayoutEffect(() => {
    if (!runtime || !host.current) return;
    const panel = new runtime.WorkspaceSearchPanel(
      host.current,
      locale === 'en',
      requestWorkspaceRead,
      (node, kind, value) => {
        if (kind === 'history') render(<WorkspaceRecordsView historyId={value} context={current.current} />, node);
        else if (kind === 'inline') render(<Rich text={value} />, node);
        else if (kind === 'prose') render(<RichProse text={value} />, node);
        else render(null, node);
      },
      stamp,
    );
    return () => panel.free();
  }, [context.session.researcherId]);
  return <div ref={host} />;
}
