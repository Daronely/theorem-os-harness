import { nativeProcess } from '../math/nativeProcess';
import type { TokenBudget } from './usageBudget';

export type TeamMemberInputs = {
  stopped: boolean;
  tasks: string[];
  budget: TokenBudget['status'];
  turnsLeft: boolean;
  timeLeft: boolean;
};
export type TeamMemberStep =
  { action: 'stop' } | { action: 'dispatch'; index: number } | { action: 'pause'; index: number; reason: string };

export function nextTeamMember(input: TeamMemberInputs): TeamMemberStep {
  if (nativeProcess) return nativeProcess.nextTeamMember(input);
  const index = input.tasks.indexOf('queued');
  if (input.stopped || index < 0) return { action: 'stop' };
  if (input.budget !== 'available' && input.budget !== 'unlimited')
    return {
      action: 'pause',
      index,
      reason: input.budget === 'usage-unavailable' ? 'math_model_usage_unavailable' : 'math_total_token_limit',
    };
  if (!input.turnsLeft) return { action: 'pause', index, reason: 'math_team_total_turn_limit' };
  return input.timeLeft ? { action: 'dispatch', index } : { action: 'stop' };
}
