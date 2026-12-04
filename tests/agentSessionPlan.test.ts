import { describe, expect, it } from 'vitest';
import { planMathAgentSession } from '../src/runtime/agentSessionPlan';
import type { MathAgentSkill } from '../src/runtime/agentSkills';

const skill = (loading: 'native' | 'file'): MathAgentSkill => ({
  name: 'fixture',
  path: '/frozen/SKILL.md',
  digest: 'a'.repeat(64),
  loading,
});

describe('workflow session requirements and selected execution contracts', () => {
  it('retains Codex sealed roles and the skill/delegation isolation guards', () => {
    expect(planMathAgentSession({ readIsolation: { environment: 'standard' }, outputSchema: {} })).toMatchObject({
      skillLoading: 'none',
      roleIsolation: 'sealed-role',
      structuredOutput: 'native-schema',
    });
    expect(() => planMathAgentSession({ readIsolation: { environment: 'standard' }, skills: [skill('file')] })).toThrow(
      'math_codex_skill_read_isolation_unsupported',
    );
    expect(planMathAgentSession({ skills: [skill('native'), skill('file')] }).skillLoading).toBe('mixed');
  });
});
