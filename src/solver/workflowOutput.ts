import workflowOutput from '../../resources/workflow-output.json';
import type { MathAgentSession } from '../runtime/agentSession';
import fs from 'node:fs';
import path from 'node:path';
import { parse as parseToml } from 'smol-toml';
import { DEEPSEEK_PROVIDER } from '../runtime/deepseek';
import { WESTLAKE_PROVIDER } from '../runtime/westlake';

/** Replay and the portable harnesses retain their file handoff contract. */
export function usesNativeWorkflowOutput(
  config: { agentHarness?: { id?: string }; execution?: string; profile?: string },
  execution: string,
  delivery?: 'native-schema' | 'file',
): boolean {
  if (delivery !== 'native-schema' || execution !== 'model' || (config.agentHarness?.id ?? 'codex') !== 'codex')
    return false;
  const file = config.profile && path.join(config.profile, 'config.toml');
  const profile = file && fs.existsSync(file) ? parseToml(fs.readFileSync(file, 'utf8')) : {};
  // These providers use a Chat bridge whose Responses request contract accepts only text output.
  return profile.model_provider !== DEEPSEEK_PROVIDER.id && profile.model_provider !== WESTLAKE_PROVIDER.id;
}

/** Set the transport explicitly without rewriting mathematical text or feedback. */
export function nativeWorkflowOutputInstructions(text: string): string {
  const delivery = workflowOutput.nativeDelivery;
  return text.startsWith(delivery) ? text : delivery + '\n\n' + text;
}

/** Never accept an earlier turn, commentary or a file in place of the completed final response. */
export function completedWorkflowOutput(session: MathAgentSession, turnId: string, maxBytes: number): string {
  const response = session.lastCompletedResponse;
  if (!response || response.turnId !== turnId) throw new Error('math_workflow_final_response_missing');
  if (Buffer.byteLength(response.text) > maxBytes) throw new Error('math_workflow_final_response_too_large');
  return response.text;
}
