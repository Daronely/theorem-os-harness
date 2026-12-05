import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import { locale } from '../i18n';
import { formatTokens, statementConfirmation } from '../presentation';
import type { ResearchBrief } from '../researchWorkspaceTypes';
import { loadMath } from './mathAssets';
import { BookmarkControl } from './researchCollections';
import { downloadResearchFile } from './researchBriefExport';
import { briefFontUsage, embedBriefFonts } from './researchBriefFonts';
import { nameOf, stamp, tx, type ResearchContext } from './researchShared';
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
    exportDocument: typeof exportHtml,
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
      exportHtml,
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

async function exportHtml(source: HTMLElement, title: string, runId: string) {
  // Keep this download tied to the clicked brief even if its preview is replaced while assets load.
  const copy = source.cloneNode(true) as HTMLElement,
    width = source.getBoundingClientRect().width;
  const sourceURL = location.href,
    language = locale;
  copy
    .querySelectorAll('[data-brief-controls],details.research-bookmark-control,.research-error')
    .forEach(element => element.remove());
  copy.querySelectorAll('details').forEach(details => (details.open = true));
  copy.querySelectorAll<HTMLAnchorElement>('a[href]').forEach(anchor => {
    const href = anchor.getAttribute('href')!;
    if (!href.startsWith('#')) anchor.href = new URL(href, sourceURL).href;
  });
  const math = await loadMath();
  // The clone has no live MathFormula effects, so finish formulas captured before the runtime was ready.
  copy.querySelectorAll<HTMLElement>('.math:not([data-math-state="ready"])').forEach(element => {
    const formula = element.title,
      fallback = element.textContent ?? '',
      suffix = fallback.startsWith(formula) ? fallback.slice(formula.length) : '';
    try {
      math.render(formula, element, {
        displayMode: element.classList.contains('math-display'),
        throwOnError: true,
        trust: false,
        strict: 'ignore',
        maxSize: 20,
        maxExpand: 1000,
        output: 'htmlAndMathml',
      });
      if (suffix) {
        const bases = element.querySelectorAll('.katex-html > .katex-base');
        (bases.item(bases.length - 1) ?? element).append(suffix);
      }
      element.classList.remove('math-source');
      element.dataset.mathState = 'ready';
    } catch {
      element.textContent = fallback;
      element.dataset.mathState = 'source';
    }
  });
  const sheets = await Promise.all(
    ['app.css', 'research.css', 'assets/katex/katex.min.css'].map(async href => {
      const url = new URL(href, sourceURL).href,
        response = await fetch(url);
      if (!response.ok)
        throw new Error(tx('导出样式未能读取，请重试。', 'Export styles could not be loaded. Please retry.'));
      return { css: await response.text(), url };
    }),
  );
  const preview = document.createElement('div');
  preview.className = 'research-page';
  preview.setAttribute('aria-hidden', 'true');
  Object.assign(preview.style, {
    position: 'fixed',
    left: '-10000px',
    top: '0',
    width: `${width}px`,
    pointerEvents: 'none',
  });
  preview.append(copy);
  document.body.append(preview);
  let embedded: string[];
  try {
    embedded = await embedBriefFonts(sheets, briefFontUsage(copy), async url => {
      const response = await fetch(url);
      if (!response.ok)
        throw new Error(tx('导出字体未能读取，请重试。', 'Export fonts could not be loaded. Please retry.'));
      const blob = await response.blob();
      return await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result));
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(new Blob([blob], { type: 'font/woff2' }));
      });
    });
  } finally {
    preview.remove();
  }
  const documentCopy = document.implementation.createHTMLDocument(title);
  documentCopy.documentElement.lang = language === 'en' ? 'en' : 'zh-CN';
  const charset = documentCopy.createElement('meta');
  charset.setAttribute('charset', 'utf-8');
  documentCopy.head.prepend(charset);
  const meta = documentCopy.createElement('meta');
  meta.name = 'viewport';
  meta.content = 'width=device-width, initial-scale=1';
  documentCopy.head.append(meta);
  const style = documentCopy.createElement('style');
  style.textContent =
    embedded.join('\n') +
    '\nbody{display:block;margin:0;padding:40px;background:#fff;color:#222}.workspace-brief{max-width:920px;margin:auto}.topbar{display:none}@media(max-width:700px){body{padding:16px}}@media print{body{padding:0}}';
  documentCopy.head.append(style);
  documentCopy.body.className = 'research-page';
  documentCopy.body.append(documentCopy.importNode(copy, true));
  downloadResearchFile(
    `theoremos-brief-${runId}.html`,
    `<!doctype html>\n${documentCopy.documentElement.outerHTML}`,
    'text/html;charset=utf-8',
  );
}
