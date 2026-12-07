/**
 * Durable Lead wake-ups. An event that needs a Lead decision is numbered and saved with the state that
 * produced it, so a restart re-asks an unanswered decision instead of re-guessing it from task statuses.
 * Conditions recomputed from durable state on every dispatch (pause or rejection digests, a reconsidered
 * blocked frontier) are not wake-ups; only one-shot events that would otherwise be lost are.
 */
export type LeadWakeReason =
  | 'initial-plan'
  | 'restored-legacy-state'
  | 'canonical-source-invalid'
  | 'task-type-invalid'
  | 'feasibility-review-reassigned'
  | 'task-check-failed'
  | 'task-repeated-attempt'
  | 'task-repeated-input-blocked'
  | 'task-blocked'
  | 'task-delivery-rejected'
  | 'worker-stopped'
  | 'integration-blocked'
  | 'conditional-recheck-failed'
  | 'research-finding'
  | 'progress-decision-requested'
  | 'route-blocker-recorded'
  | 'route-reopened'
  | 'review-changes-requested'
  | 'statement-review-rejected'
  | 'assembly-failed'
  | 'plan-rejected'
  | 'lead-draft-preserved'
  | 'lead-checkpoint-unchanged'
  | 'lead-turn-superseded'
  | 'lead-turn-interrupted'
  | 'lead-turn-rejected'
  | 'lead-pause-idle'
  | 'peers-idle'
  | 'goal-progress-review';

/**
 * `requested` numbers wake-ups; `consumed` is the last one a dispatch took or a dedupe gate answered;
 * `settled` is the last consumed one whose Lead turn ended. Always settled <= consumed <= requested.
 */
export type LeadWakes = {
  requested: number;
  consumed: number;
  settled: number;
  recent?: { seq: number; reason: LeadWakeReason; at: number }[];
};
