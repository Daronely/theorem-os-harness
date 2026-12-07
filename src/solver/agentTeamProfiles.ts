import fs from 'node:fs';
import path from 'node:path';
import { z } from 'zod';
import { assertMathAgentSkillsCurrent, type MathAgentSkill } from '../runtime/agentSkills';

type Profile = {
  id: string;
  name: string;
  nameZh?: string;
  alias?: string;
  kind: 'domain' | 'work';
};

const digest = z.string().regex(/^[a-f0-9]{64}$/u);
export const agentTeamProfileEvidenceSchema = z
  .object({
    schema: z.literal('theorem-os.agent-team-profile-evidence.v1'),
    skillDigest: digest,
    selected: z.array(z.string()),
    loaded: z.array(z.string()),
    unresolved: z.array(z.string()),
    sources: z.array(
      z
        .object({
          profileId: z.string(),
          kind: z.enum(['profile', 'collected-reading', 'personal-expert']),
          assetVersion: z.string().optional(),
          releaseDigest: digest.optional(),
          loading: z.enum(['injected', 'available-on-demand']).optional(),
          file: z.string(),
          heading: z.string(),
          anchor: z.string(),
          firstLine: z.number().int().positive(),
          lastLine: z.number().int().positive(),
          digest,
          fileDigest: digest,
        })
        .strict(),
    ),
  })
  .strict();

function read(directory: string, file: string): string {
  const absolute = path.join(directory, file);
  return fs.existsSync(absolute) ? fs.readFileSync(absolute, 'utf8') : '';
}

/** The pinned Skill is the catalogue; task text never supplies filesystem paths. */
export function eligibleAgentTeamProfiles(directory: string): Profile[] {
  const domains = read(directory, 'references/domain-experts.md');
  const result: Profile[] = [];
  for (const match of domains.matchAll(
    /^\| (D\d{3}) \| \[([^\]]+)\]\((domain-experts\/[a-z-]+\.md)#([a-z0-9-]+)\) \| ([^|]+) \| `([^`]+)` \|$/gmu,
  )) {
    result.push({
      id: match[1]!,
      name: match[5]!.trim(),
      nameZh: match[2]!,
      alias: match[6]!,
      kind: 'domain',
    });
  }
  const roles = read(directory, 'references/team-roles.md');
  for (const match of roles.matchAll(/^\| (.+?) \(`([a-z-]+)`\) \| [^|\n]* \|(?: ([^|\n]+) \|)?$/gmu)) {
    const link = /^\[([^\]]+)\]\(([a-z-]+\.md)#([a-z-]+)\)$/u.exec(match[1]!);
    const name = link?.[1] ?? match[1]!;
    const hasSection = link || roles.split('\n').some(line => line.startsWith('### ' + name + ' — '));
    if (match[2] !== 'lead' && hasSection)
      result.push({
        id: match[2]!,
        name,
        ...(match[3]?.trim() && { nameZh: match[3].trim() }),
        kind: 'work',
      });
  }
  return result;
}

/** A preference identifies catalogue knowledge without loading it into any member. */
export function getPreferredAgentTeamProfiles(skill: MathAgentSkill, names: readonly string[]): string[] {
  if (!names.length) return [];
  assertMathAgentSkillsCurrent([skill]);
  return normalizeTeamProfilePreferences(eligibleAgentTeamProfiles(path.dirname(skill.path)), names);
}

export function normalizeTeamProfilePreferences(
  catalogue: readonly { id: string; alias?: string }[],
  names: readonly string[],
): string[] {
  return [
    ...new Set(
      names.map(value => {
        const name = value.trim();
        const entry = catalogue.find(profile => profile.id === name || profile.alias === name);
        if (!entry) throw new Error('math_team_preferred_profile_invalid: ' + JSON.stringify(name));
        return entry.id;
      }),
    ),
  ].sort();
}
