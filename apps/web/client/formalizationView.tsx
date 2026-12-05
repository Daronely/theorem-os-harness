import { render } from 'preact';
import { useLayoutEffect, useRef } from 'preact/hooks';
import type { WebFormalizationReport } from '../shared';
import { formatDateTime } from '../presentation';
import { t } from '../i18n';
import { ChosenBar, Correspondences, OriginalText, originalPieces, type FragmentStep } from './correspondence';
import { LeanName, Rich } from './richText';
import { Icon } from './ui/Icon';
import { BackgroundReview } from './backgroundReview';
import { downloadLean } from './downloadLean';

/** What formalization.ts draws from; correspondence marks and items carry data-action="correspondence". */
export type FormalizationView = {
  report: WebFormalizationReport;
  pane: 'lean' | 'prose';
  active: ReadonlySet<number>;
  step?: FragmentStep;
  confirmed?: boolean;
};

function Toolbar({ report, pane }: FormalizationView) {
  const button = (value: 'lean' | 'prose', label: string) => (
    <button type="button" data-action="pane" data-pane={value} aria-pressed={pane === value}>
      {label}
    </button>
  );
  return (
    <>
      <div class="explain-target">
        <span class="explain-target-label">
          {report.targets.length > 1 ? t('目标定理 ({0})', report.targets.length) : t('目标定理')}
        </span>
        {report.targets.map(item => (
          <code key={item.name} translate={false}>
            <LeanName name={item.name} />
          </code>
        ))}
      </div>
      <button type="button" class="text-button" data-download-statement onClick={() => downloadLean(report.statement)}>
        <Icon name="download" />
        {t('下载 Lean')}
      </button>
      <div class="source-switch explain-pane-switch" role="group" aria-label={t('显示的一侧')}>
        {button('lean', 'Lean')}
        {button('prose', t('原题'))}
      </div>
    </>
  );
}

/** The right pane: the original with its matched fragments, each correspondence, the blind back-translation, plan and reviews. */
function Report({ report, active, confirmed, renderEvidence }: FormalizationView & { renderEvidence: RenderEvidence }) {
  const direct = report.semanticReview === 'not-performed';
  const pieces = originalPieces(report.original, report.correspondences);
  const located = pieces.some(piece => report.correspondences[piece.quote]!.lean.length),
    wider = pieces.some(piece => piece.wider.length);
  return (
    <article class="explain-document">
      <p class="explain-notice">
        <Icon name={direct ? 'circle-check' : 'triangle-alert'} />
        <span>
          {direct
            ? t('Lean 编译通过。证明仍需独立验收。')
            : confirmed
              ? t('你已确认此陈述作为研究原题。证明仍需独立验收。')
              : t(
                  '这份 Lean 陈述由模型写出。另一个模型只看 Lean，把它译回数学；{0} 个审核模型拿原题逐项对照 Lean 陈述和这份回译后才通过，未经人工审阅。Lean 只检查了陈述能编译，没有检查它是否忠实于原题。',
                  report.reviews.length,
                )}
        </span>
      </p>
      {report.backgroundReview && <BackgroundReview review={report.backgroundReview} />}
      <section class="explain-section formal-problem" aria-labelledby="formal-original-heading">
        <header class="explain-section-head">
          <div class="explain-section-meta">
            <code translate={false}>
              <LeanName name={report.problemId} />
            </code>
          </div>
          <h3 id="formal-original-heading">{t('原题')}</h3>
        </header>
        <OriginalText original={report.original} correspondences={report.correspondences} active={active} />
        {located && (
          <p class="formal-note">
            <Icon name="locate-fixed" />
            <span>
              {wider
                ? t(
                    '点原文中划线的片段，标出审核模型认定与它对应的 Lean，再点一次，选中包含它的更长片段；点 Lean 的一行，找出写在这一行的对照。',
                  )
                : t('点原文中划线的片段，标出审核模型认定与它对应的 Lean；点 Lean 的一行，找出写在这一行的对照。')}
            </span>
          </p>
        )}
      </section>
      {report.correspondences.length > 0 && (
        <section class="explain-section" aria-labelledby="formal-correspondence-heading">
          <header class="explain-section-head">
            <h3 id="formal-correspondence-heading">
              {t('原题与 Lean 陈述的对照 ({0})', report.correspondences.length)}
            </h3>
          </header>
          <Correspondences
            original={report.original}
            statement={report.statement}
            correspondences={report.correspondences}
            active={active}
          />
        </section>
      )}
      <Evidence report={report} renderEvidence={renderEvidence} />
    </article>
  );
}
export type RenderEvidence = (
  host: HTMLElement,
  report: WebFormalizationReport,
  translate: typeof t,
  rich: (host: HTMLElement, text: string) => void,
  date: typeof formatDateTime,
) => void;

function Evidence({ report, renderEvidence }: { report: WebFormalizationReport; renderEvidence: RenderEvidence }) {
  const host = useRef<HTMLDivElement>(null);
  const evidence = JSON.stringify([
    report.evidenceSha256,
    report.backtranslation,
    report.plan,
    report.coverage,
    report.reviews,
    report.semanticReview,
  ]);
  useLayoutEffect(() => {
    const root = host.current!;
    const slots: HTMLElement[] = [];
    renderEvidence(
      root,
      report,
      t,
      (node, text) => {
        slots.push(node);
        render(<Rich text={text} />, node);
      },
      formatDateTime,
    );
    return () => {
      for (const slot of slots) render(null, slot);
    };
  }, [evidence, renderEvidence]);
  return <div ref={host} class="formal-evidence" />;
}

export function renderFormalization(
  hosts: { toolbar: HTMLElement; chosen: HTMLElement; prose: HTMLElement },
  view: FormalizationView,
  renderEvidence: RenderEvidence,
) {
  render(<Toolbar {...view} />, hosts.toolbar);
  render(
    view.step ? (
      <ChosenBar original={view.report.original} correspondences={view.report.correspondences} step={view.step} />
    ) : null,
    hosts.chosen,
  );
  render(<Report {...view} renderEvidence={renderEvidence} />, hosts.prose);
}
