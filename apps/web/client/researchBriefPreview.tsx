import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { formatTokens, statementConfirmation } from '../presentation';
import type { ResearchBrief } from '../researchWorkspaceTypes';
import { loadMath, type MathRuntime } from './mathAssets';
import { BookmarkControl } from './researchCollections';
import { nameOf, stamp, type ResearchContext } from './researchShared';
import { evidenceStatus } from './researchWorkspace';
import { Rich, RichProse } from './richText';

type BriefView = { update(brief: ResearchBrief): void; free(): void };
type FormatKind = 'tokens' | 'date' | 'status' | 'name' | 'confirmation';
type Formalization = NonNullable<ResearchBrief['formalization']>;
type Runtime = {
  ResearchBriefView: new (
    root: HTMLElement,
    english: boolean,
    format: (kind: FormatKind, value: unknown) => string,
    mount: (node: Element, kind: 'inline' | 'prose' | 'bookmark' | 'clear', value: unknown) => void,
    loadMath: () => Promise<MathRuntime>,
  ) => BriefView;
};

let runtime: Runtime | undefined;
export function setResearchBriefRuntime(value: Runtime) {
  runtime = value;
}

function format(kind: FormatKind, value: unknown): string {
  if (kind === 'confirmation') {
    const [confirmation, mode] = value as [Formalization['confirmation'], Formalization['reviewMode']];
    return statementConfirmation(confirmation, false, mode);
  }
  if (kind === 'tokens') return formatTokens(Number(value));
  if (kind === 'date') return stamp(String(value));
  if (kind === 'status') return evidenceStatus(String(value));
  return nameOf(String(value));
}

export function BriefPreview({ brief, context }: { brief: ResearchBrief; context: ResearchContext }) {
  const article = useRef<HTMLElement>(null);
  const view = useRef<BriefView>();
  const latest = useRef(context);
  latest.current = context;
  useLayoutEffect(() => {
    if (!runtime || !article.current) return;
    const mounted = new runtime.ResearchBriefView(
      article.current,
      locale === 'en',
      format,
      (node, kind, value) => {
        if (kind === 'clear') render(null, node);
        else if (kind === 'inline') render(<Rich text={String(value)} />, node);
        else if (kind === 'prose') render(<RichProse text={String(value)} />, node);
        else {
          const [runId, projectId] = value as [string, string | undefined];
          render(
            <BookmarkControl
              context={latest.current}
              target={{ kind: 'run', runId, ...(projectId ? { projectId } : {}) }}
            />,
            node,
          );
        }
      },
      loadMath,
    );
    view.current = mounted;
    return () => {
      mounted.free();
      view.current = undefined;
    };
  }, [context.session.authenticated, context.session.researcherId]);
  useLayoutEffect(() => {
    view.current?.update(brief);
  }, [brief, context.session.authenticated, context.session.researcherId]);

  return <article ref={article} class="workspace-brief" data-research-brief />;
}
