import type { WebFormalizationProgress } from './formalizationTypes';
import { t } from './i18n';
import stopReasons from './formalizationStopReasons.json';

export function formalizationPhaseText(phase: WebFormalizationProgress['phase'] | undefined, translate = t): string {
  switch (phase) {
    case 'queued':
      return translate('等待开始');
    case 'preparing':
      return translate('准备证明环境');
    case 'planning':
      return translate('理解题目与定义');
    case 'generating':
      return translate('生成 Lean 陈述');
    case 'compiling':
      return translate('检查 Lean 陈述');
    case 'translating':
      return translate('核对自然语言与 Lean');
    case 'reviewing':
      return translate('审核原题一致性');
    case 'finishing':
      return translate('整理形式化结果');
    default:
      return translate('形式化');
  }
}

/** What a formalization stop code means for the reader; an unknown code keeps a generic sentence and is shown as the diagnostic. */
export function formalizationReasonText(reason: string, tOverride = t): string {
  const key = reason.split(':')[0];
  return tOverride(
    Object.hasOwn(stopReasons, key) ? stopReasons[key as keyof typeof stopReasons] : stopReasons.default,
  );
}

export function formalizationNextStep(reason: string): string {
  if (['formalization_token_limit', 'math_total_token_limit', 'formalization_time_limit'].includes(reason))
    return t('先核对本次用量和预算；如需再试，可重新发送原题。不会自动重试，也不会自动增加预算。');
  if (['formalization_research_queue_failed', 'formalization_research_interrupted'].includes(reason))
    return t('保留这份陈述，点击「继续证明」重新进入证明队列。');
  if (
    [
      'formalization_runtime_unavailable',
      'formalization_interrupted',
      'formalization_role_isolation_failed',
      'formalization_isolation_failed',
    ].includes(reason)
  )
    return t('待服务恢复后可重新发送原题；持续失败时请提供错误代码联系管理员。不会自动重试。');
  if (['formalization_source_too_large', 'formalization_rounds_exhausted'].includes(reason))
    return t('检查题目范围与表述后重新发送；不会自动重试。');
  return t('可重新发送原题。若多次失败，请提供错误代码。');
}
