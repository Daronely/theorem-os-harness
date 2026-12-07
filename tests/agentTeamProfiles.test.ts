import path from 'node:path';
import { expect, it } from 'vitest';
import { readMathAgentSkill } from '../src/runtime/agentSkills';
import { mathDigest } from '../src/math/mathRuntimeIo';
import {
  agentTeamProfileEvidenceSchema,
  eligibleAgentTeamProfiles,
  getPreferredAgentTeamProfiles,
} from '../src/solver/agentTeamProfiles';

const skill = readMathAgentSkill(path.resolve('skills/theoremos-research/SKILL.md'));

it('lists skill profiles and resolves catalogue aliases without selecting Lead', () => {
  const profiles = eligibleAgentTeamProfiles(path.dirname(skill.path));
  expect(profiles.filter(({ kind }) => kind === 'domain').map(({ id }) => id)).toEqual(
    Array.from({ length: 100 }, (_, index) => 'D' + String(index + 1).padStart(3, '0')),
  );
  expect(profiles).toContainEqual(expect.objectContaining({ id: 'certificate-engineer', kind: 'work' }));
  expect(profiles.map(({ id }) => id)).not.toContain('lead');
  expect(getPreferredAgentTeamProfiles(skill, ['graph-theory', 'prover', 'D064'])).toEqual(['D064', 'prover']);
  expect(() => getPreferredAgentTeamProfiles(skill, ['lead'])).toThrow('math_team_preferred_profile_invalid');
});

it('reads historical evidence recorded before the loading label', () => {
  const evidence = {
    schema: 'theorem-os.agent-team-profile-evidence.v1',
    skillDigest: mathDigest('historical-skill'),
    selected: ['D041', 'prover'],
    loaded: ['D041', 'prover'],
    unresolved: [],
    sources: [
      {
        profileId: 'D041',
        kind: 'profile',
        file: 'references/domain-experts/analysis.md',
        heading: 'real-analysis',
        anchor: 'real-analysis',
        firstLine: 3,
        lastLine: 12,
        digest: mathDigest('saved passage'),
        fileDigest: mathDigest('saved Markdown'),
      },
    ],
  };
  expect(agentTeamProfileEvidenceSchema.parse(evidence)).toEqual(evidence);
});
