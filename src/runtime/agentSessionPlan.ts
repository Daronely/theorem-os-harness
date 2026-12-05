import type { MathAgentOptions, MathAgentSessionPlan } from './agentSession';

type Request = Pick<MathAgentOptions, 'skills' | 'readIsolation' | 'outputSchema'> & {
  completedOutput?: MathAgentOptions['completedOutput'] | boolean;
};

export function planMathAgentSession(request: Request): MathAgentSessionPlan {
  if (request.readIsolation && request.skills?.length) throw new Error('math_codex_skill_read_isolation_unsupported');
  const loading = new Set(request.skills?.map(skill => skill.loading));
  return Object.freeze({
    schema: 'theorem-os.agent-session-plan.v1',
    harness: 'codex',
    skillLoading: loading.size > 1 ? 'mixed' : loading.has('native') ? 'native' : loading.has('file') ? 'file' : 'none',
    roleIsolation: request.readIsolation ? 'sealed-role' : 'run-workspace',
    structuredOutput: request.outputSchema
      ? 'native-schema'
      : request.completedOutput
        ? 'validated-output-file'
        : 'none',
    continuation: 'native-session',
  });
}
