import type { WebExplanationSpan, WebFormalizationReport } from '../shared';
import { mountLocaleSwitch, t } from '../i18n';
import { wholeQuotes } from './explainText';
import { renderFormalization, type RenderEvidence } from './formalizationView';
import type { FragmentStep } from './correspondence';
import { highlightSpans, reportData, reportLeanRows, spanScrollLeft } from './leanPane';

type View = { pane: 'lean' | 'prose'; active: number[]; step: FragmentStep | null };
type MountReport = (
  evidence: string,
  wholeQuotes: Uint32Array,
  render: (view: View) => void,
  highlight: (name: string, spans: WebExplanationSpan[]) => void,
  scrollLeft: (span: WebExplanationSpan) => number,
) => void;

const $ = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;

/** The report bundle injects a synchronous Rust controller so the page can open from disk. */
export function startFormalization(mountReport: MountReport, renderEvidence: RenderEvidence) {
  mountLocaleSwitch($<HTMLButtonElement>('#locale-switch'));
  const report = reportData<WebFormalizationReport>();
  $('#formal-loading').hidden = true;
  if (!report) {
    $('#formal-missing').hidden = false;
    return;
  }
  document.title = `${report.problemId} · ${t('形式化对照')} · TheoremOS`;
  $('#formal-problem-id').textContent = report.problemId;
  const rows = reportLeanRows(report.statement);
  const fragment = document.createDocumentFragment();
  fragment.append(...rows);
  $('#formal-lean-code').replaceChildren(fragment);
  $('#formal-lean-count').textContent = t('{0} 行', rows.length);
  const hosts = { toolbar: $('#formal-toolbar'), chosen: $('#formal-chosen'), prose: $('#formal-prose') };
  const wholeLean = wholeQuotes(
    report.statement,
    report.correspondences.map(item => (item.lean.length ? item.leanText : null)),
  );
  $('#formal-content').hidden = false;
  mountReport(
    JSON.stringify({
      targets: report.targets.map(item => ({ lines: item.lines })),
      correspondences: report.correspondences.map(item => ({ lean: item.lean })),
    }),
    Uint32Array.from(wholeLean),
    ({ pane, active, step }) =>
      renderFormalization(hosts, { report, pane, active: new Set(active), ...(step ? { step } : {}) }, renderEvidence),
    (name, spans) => highlightSpans(name, rows, spans),
    span => spanScrollLeft($('#formal-lean'), rows, span),
  );
}
