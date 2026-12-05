import type { WebGuidanceRecord, WebObservation } from '../collaboration';
import { createElement, observedTime, recipientLabel, workerNames } from './collaborationUi';
import { taskNames } from './agentRoute';
import { renderSection } from './ui/Section';
import { localizeText, t } from '../i18n';

const statusLabel: Record<string, string> = {
  queued: t('排队中'),
  deferred: t('暂缓'),
  delivered: t('已送达'),
  failed: t('失败'),
  rejected: t('已拒绝'),
  unknown: t('结果尚未确认'),
};
export class GuidanceHistory {
  readonly element = createElement('section', 'collab-guidance');
  private observation?: WebObservation;
  private records = new Map<string, WebGuidanceRecord>();

  constructor() {
    this.element.hidden = true;
    this.render();
  }

  update(observation: WebObservation | undefined) {
    if (!observation || observation === this.observation) return;
    this.observation = observation;
    for (const record of observation.guidance) this.remember(record);
    this.element.hidden = this.records.size === 0;
    this.render();
  }

  private name(kind: WebGuidanceRecord['recipient']['kind'], id: string) {
    const inspection = this.observation?.inspection;
    if (kind === 'task') return taskNames(inspection?.tasks ?? []).get(id) ?? id;
    if (kind === 'worker') return workerNames(inspection?.workers).get(id) ?? id;
    return id;
  }

  private record(record: WebGuidanceRecord) {
    // Ids, the task version and the observation it was written against stay in the tooltip for whoever needs them.
    const trace = [
      record.id,
      record.taskRef && t('任务 {0} · 版本 {1}', record.taskRef.id, record.taskRef.version),
      t('依据观察 #{0} · {1}', record.observationRef.sequence, record.observationRef.stateDigest),
    ]
      .filter(Boolean)
      .join('\n');
    const recipient =
      record.recipient.kind === 'lead'
        ? 'Lead'
        : `${recipientLabel(record.recipient.kind)} ${this.name(record.recipient.kind, record.recipient.id ?? '')}`;
    return (
      <article key={record.id} class="collab-guidance-record" title={trace}>
        <div>
          <strong>{recipient}</strong>
          <span class="badge">{statusLabel[record.status]}</span>
        </div>
        <p>{localizeText(record.text)}</p>
        <small>
          {observedTime(record.updatedAt)}
          {record.deliveredTo?.length
            ? t(' · 接收 {0}', record.deliveredTo.map(id => this.name('worker', id)).join(', '))
            : ''}
        </small>
        {record.reason && <p class="collab-help">{record.reason}</p>}
      </article>
    );
  }

  private render() {
    renderSection(
      this.element,
      <>
        <div class="collab-section-heading"><h3>{t('指导记录')}</h3></div>
        <div data-collab-guidance-records>{[...this.records.values()].map(record => this.record(record))}</div>
      </>,
    );
  }

  private remember(record: WebGuidanceRecord) {
    const old = this.records.get(record.id);
    if (
      old &&
      (old.updatedAt > record.updatedAt ||
        ((old.status === 'delivered' || old.status === 'failed') && record.status !== old.status))
    )
      return;
    this.records.set(record.id, record);
  }

}
