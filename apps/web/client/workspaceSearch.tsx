import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { ResearchHistoryReader } from './researchHistory';
import { api, errorText, stamp, type ResearchContext } from './researchShared';
import { hasResearchSession, ResearchHttpError, ResearchSessionChangedError } from './researchTransport';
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

async function request(url: string, signal: AbortSignal) {
  while (true) {
    try {
      return await api(url, { signal });
    } catch (error) {
      const renewed =
        error instanceof ResearchSessionChangedError || (error instanceof DOMException && error.name === 'AbortError');
      const backoff = error instanceof ResearchHttpError && error.retryAt > Date.now();
      if (renewed && !signal.aborted && !backoff && hasResearchSession()) continue;
      throw { message: errorText(error), status: error instanceof ResearchHttpError ? error.status : undefined };
    }
  }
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
      request,
      (node, kind, value) => {
        if (kind === 'history') render(<ResearchHistoryReader id={value} context={current.current} />, node);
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
