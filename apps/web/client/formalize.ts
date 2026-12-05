import { h, render } from 'preact';
import type { WebExplanationSpan, WebFormalizationReport } from '../shared';
import type { WebFormalization } from '../formalizationTypes';
import { locale, localeTag, localizeMessage, mountLocaleSwitch, sentences, t } from '../i18n';
import { researchExamples } from '../problemExamples';
import { webTaskEnvironment } from '../environment';
import { formalizationReasonText, formalizationNextStep } from '../formalizationReasons';
import { Rich } from './richText';
import type { FragmentStep } from './correspondence';
import { renderFormalization, type RenderEvidence } from './formalizationView';
import { buildLeanRows, highlightSpans } from './leanPane';
import { webDraftOwner } from './ownedDrafts';
import { loadLeanSource } from './sourceText';
import { setEvidenceRuntime } from './evidenceRuntime';

const shell = document.querySelector<HTMLElement>('.formalize-shell')!;
const $ = <T extends HTMLElement>(selector: string) => shell.querySelector<T>(selector)!;
mountLocaleSwitch(document.querySelector<HTMLButtonElement>('#locale-switch')!);
$<HTMLSelectElement>('#formalize-environment').value = webTaskEnvironment;

const boot = new AbortController();
let edited = false;
for (const [selector, event] of [
  ['#formalize-original', 'input'],
  ['#formalize-environment', 'change'],
  ['#formalize-effort', 'change'],
] as const) {
  $(selector).addEventListener(
    event,
    () => {
      edited = true;
    },
    { signal: boot.signal },
  );
}

type ReportSelection = {
  pane: 'lean' | 'prose';
  active: number[];
  step: FragmentStep | null;
  confirmed: boolean;
};

type FormalizationConfig = {
  language: typeof locale;
  locale: string;
  environment: string;
  edited: boolean;
  examples: typeof researchExamples;
  translate: typeof t;
  localize: typeof localizeMessage;
  owner: typeof webDraftOwner;
  titles: (node?: Element, title?: string) => void;
  reason: (reason: NonNullable<WebFormalization['reason']>) => string;
  report: (item?: WebFormalization) => void;
};
type FormalizationModule = NonNullable<Awaited<ReturnType<typeof loadLeanSource>>> & {
  mount_formalization(shell: HTMLElement, config: FormalizationConfig): { free(): void };
  render_formalization_evidence: RenderEvidence;
  mount_hosted_formalization_report(
    review: HTMLElement,
    source: (statement?: string) => HTMLElement[],
    render: (report: WebFormalizationReport | undefined, selection: ReportSelection) => void,
    highlight: (rows: HTMLElement[], spans: WebExplanationSpan[]) => void,
  ): { update(item?: WebFormalization): void; free(): void };
};

async function start() {
  try {
    const module = (await loadLeanSource()) as FormalizationModule | undefined;
    if (!module) throw new Error(t('请求失败，请稍后重试。'));
    setEvidenceRuntime(module);
    const hosts = {
      toolbar: $('#formalize-report-toolbar'),
      chosen: $('#formalize-chosen'),
      prose: $('#formalize-prose'),
    };
    const reader = module.mount_hosted_formalization_report(
      $('#formalize-review'),
      statement => {
        const rows = statement === undefined ? [] : buildLeanRows(statement);
        $('#formalize-code').replaceChildren(...rows);
        return rows;
      },
      (report, { pane, active, step, confirmed }) => {
        if (report) {
          renderFormalization(
            hosts,
            { report, pane, active: new Set(active), confirmed, ...(step ? { step } : {}) },
            module.render_formalization_evidence,
          );
        } else {
          for (const host of Object.values(hosts)) render(null, host);
        }
      },
      (rows, spans) => highlightSpans('explain-use', rows, spans),
    );
    const page = module.mount_formalization(shell, {
      language: locale,
      locale: localeTag,
      environment: webTaskEnvironment,
      edited,
      examples: researchExamples,
      translate: t,
      localize: localizeMessage,
      owner: webDraftOwner,
      titles(node, title) {
        if (node) render(h(Rich, { text: title ?? '', inline: true }), node);
        else
          for (const existing of $('#formalize-list').querySelectorAll('.formalize-record-title'))
            render(null, existing);
      },
      reason: code => sentences(formalizationReasonText(code), formalizationNextStep(code)),
      report: item => reader.update(item),
    });
    const dispose = (event: PageTransitionEvent) => {
      if (event.persisted) return;
      window.removeEventListener('pagehide', dispose);
      page.free();
      reader.free();
    };
    window.addEventListener('pagehide', dispose);
  } catch (cause) {
    const note = $('#formalize-error');
    note.textContent = cause instanceof Error ? cause.message : t('请求失败，请稍后重试。');
    note.hidden = false;
  } finally {
    boot.abort();
  }
}
void start();
