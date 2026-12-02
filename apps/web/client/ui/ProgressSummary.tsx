import { render } from 'preact';
import { t } from '../../i18n';

export type Meter = { name: string; segments: { key: string; label: string; count: number }[] };
export type ProgressSummaryProps = {
  proof: { checked: number; total: number; meter: Meter };
  agents: { working: number; total: number; meter: Meter };
  /** `rejected`: the acceptance ran and failed, which is not the same as not having run yet. */
  accepted: boolean;
  rejected?: boolean;
  completedResearch: number;
  /** After the run the Agent card counts who took part instead of who is working now. */ ended: boolean;
};

// Segments stay mounted while their count is non-zero, so width changes animate in place.
function MeterBar({ meter }: { meter: Meter }) {
  const shown = meter.segments.filter(segment => segment.count > 0),
    total = shown.reduce((sum, segment) => sum + segment.count, 0);
  return (
    <>
      <div class="collab-meter" data-meter={meter.name} aria-hidden="true">
        {shown.map(segment => (
          <span
            key={segment.key}
            class={`collab-meter-${segment.key}`}
            data-count={segment.count}
            style={{ width: `${(segment.count / total) * 100}%` }}
          />
        ))}
      </div>
      <ul class="collab-meter-legend">
        {shown.map(segment => (
          <li key={segment.key} class={`collab-meter-${segment.key}`}>
            {segment.label} {segment.count}
          </li>
        ))}
      </ul>
    </>
  );
}

function ProgressSummary(props: ProgressSummaryProps) {
  return (
    <div class="collab-metrics">
      {props.proof.total ? (
        <div>
          <span>{t('证明任务')}</span>
          <strong>
            {props.proof.checked} / {props.proof.total}
          </strong>
          <small>{t('已记录检查')}</small>
          <MeterBar meter={props.proof.meter} />
        </div>
      ) : (
        <div>
          <span>{t('证明任务')}</span>
          <strong>{t('未拆分')}</strong>
          <small>{t('直接证明完整原题')}</small>
        </div>
      )}
      {props.ended ? (
        <div>
          <span>{t('Agent 数量')}</span>
          <strong>{props.agents.total}</strong>
          <small>{t('参与了这次研究')}</small>
        </div>
      ) : (
        <div>
          <span>{t('Agent 数量')}</span>
          <strong>
            {props.agents.working} / {props.agents.total}
          </strong>
          <small>{t('实际工作中')}</small>
          <MeterBar meter={props.agents.meter} />
        </div>
      )}
      <div>
        <span>
          {t('最终验收')}
          <span class="collab-expert-term"> S3</span>
        </span>
        <strong class={props.accepted ? 'collab-accepted' : props.rejected ? 'collab-rejected' : ''}>
          {props.accepted
            ? t('验收通过')
            : props.rejected
              ? t('验收未通过')
              : props.ended
                ? t('没有验收结果')
                : t('尚未验收通过')}
        </strong>
        <small>{t('以完整报告独立判断')}</small>
        {props.completedResearch > 0 && <small>{t('研究任务已完成 {0} 项', props.completedResearch)}</small>}
      </div>
    </div>
  );
}

/** Without an observation the summary is the page's only status line; `empty` says why. */
export function renderProgressSummary(root: HTMLElement, props: ProgressSummaryProps | { empty: string }) {
  render(
    'empty' in props ? (
      <div class="collab-empty" data-collab-empty>
        {props.empty}
      </div>
    ) : (
      <ProgressSummary {...props} />
    ),
    root,
  );
}
