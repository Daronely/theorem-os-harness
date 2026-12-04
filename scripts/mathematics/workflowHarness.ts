import path from 'node:path';
import type { FormalizationModelConfiguration } from '../../src/math/formalizationWorkflow';
import type { MathAgentOptions } from '../../src/runtime/agentSession';
import { planMathAgentSession } from '../../src/runtime/agentSessionPlan';
import { bindResearchHarness, requireCodexHarness } from '../../src/runtime/researchHarness';

export const workflowHarnessFlags = ['harness', 'harness-profile', 'harness-executable'] as const;

/** Only explicit new selections add a binding; historical default request bytes remain unchanged. */
export function withWorkflowHarness(
  flags: ReadonlyMap<string, string>,
  configuration: FormalizationModelConfiguration,
  readIsolation?: MathAgentOptions['readIsolation'],
  prefix = '',
): FormalizationModelConfiguration {
  if (!workflowHarnessFlags.some(name => flags.has(prefix + name))) return configuration;
  requireCodexHarness(flags.get(prefix + 'harness') ?? 'codex');
  const codex = prefix ? undefined : flags.get('codex');
  const selectedExecutable = flags.get(prefix + 'harness-executable');
  if (codex && selectedExecutable && codex !== selectedExecutable)
    throw new Error('conflicting --codex and --harness-executable');
  const profileValue = flags.get(prefix + 'harness-profile') ?? (prefix ? undefined : flags.get('profile'));
  const profile = path.resolve(profileValue ?? configuration.profile);
  planMathAgentSession({ readIsolation });
  const binding = bindResearchHarness('codex', selectedExecutable ?? configuration.executable, profile);
  return { ...configuration, profile: binding.profile, executable: binding.executable, agentHarness: binding };
}
