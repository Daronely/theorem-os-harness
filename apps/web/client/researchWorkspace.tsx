import { nameOf, tx } from './researchShared';

export const evidenceStatus = (status: string) =>
  (
    ({
      accepted: tx('验收通过', 'Accepted'),
      confirmed: tx('已确认', 'Confirmed'),
      approved: tx('审核通过', 'Approved'),
      checked: tx('检查通过', 'Checked'),
      applied: tx('已应用', 'Applied'),
      recorded: tx('已记录', 'Recorded'),
      goal: tx('原题目标', 'Original goal'),
      lemma: tx('辅助引理', 'Helper lemma'),
      research: tx('研究任务', 'Research task'),
      sketch: tx('证明思路', 'Proof sketch'),
      evaluated_passed: tx('完整原题验收通过', 'Full problem accepted'),
      limit_reached: tx('达到预算后结束', 'Stopped at the budget limit'),
      evaluated_failed: tx('验收未通过', 'Acceptance failed'),
      evaluated_rejected: tx('验收未通过', 'Acceptance failed'),
    }) as Record<string, string>
  )[status] ?? nameOf(status);
