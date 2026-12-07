import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { canonicalMathJson, mathDigest } from '../src/math/mathRuntimeIo';
import {
  inspectAgentTeamResearchArtifact,
  type AgentTeamResearchArtifactReference,
  type AgentTeamResearchState,
} from '../src/solver/agentTeamResearch';
import { writeArchivedAgentTeamResearch } from './helpers/agentTeamResearch';

const directories: string[] = [];
afterEach(() => {
  for (const directory of directories.splice(0)) fs.rmSync(directory, { recursive: true, force: true });
});
function fixture(text?: string, status: 'completed' | 'interrupted' = 'completed') {
  const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'agent-team-research-')));
  directories.push(directory);
  const state: AgentTeamResearchState = {
    runId: 'research-fixture',
    environmentDigest: mathDigest('environment'),
    problem: { receiptDigest: mathDigest('receipt') },
  };
  const summary = 'A tentative argument and its remaining gaps.';
  const reference = writeArchivedAgentTeamResearch({
    state,
    directory,
    agentId: 'domain_expert',
    taskId: 'task-1',
    commit: 'a'.repeat(40),
    summary,
    status,
    text,
  });
  return { reference, state, summary };
}
const inspect = (
  reference: AgentTeamResearchArtifactReference,
  state: AgentTeamResearchState,
  offset?: number,
  limit?: number,
) => inspectAgentTeamResearchArtifact({ reference, state, offset, limit });
const rewrite = (file: string, value: unknown) => {
  fs.chmodSync(file, 0o600);
  fs.writeFileSync(file, canonicalMathJson(value));
};

describe('Fixed advisory agent-team research artifacts', () => {
  it('reads fixed notes and their bindings from the archive', () => {
    const notes = '\uFEFF# 数学研究\r\nA tentative lemma 🙂\n\n';
    const { reference, state, summary } = fixture(notes);
    const result = inspect(reference, state);
    expect(result).toEqual({
      id: reference.id,
      agentId: reference.agentId,
      taskId: reference.taskId,
      commit: reference.commit,
      summary,
      status: 'completed',
      advisory: true,
      originalProblemAcceptance: 'not-assessed',
      notes: {
        file: 'RESEARCH.md',
        sha256: mathDigest(Buffer.from(notes)),
        bytes: Buffer.byteLength(notes),
        text: notes,
        offset: 0,
        truncated: false,
        totalCharacters: Array.from(notes).length,
      },
    });
  });

  it('retains complete long UTF-8 notes and reconstructs them with capped pages', () => {
    const notes = '研究🙂 line\n'.repeat(6000) + 'Complete ending.\n';
    const { reference, state } = fixture(notes);
    let offset = 0,
      reconstructed = '',
      pages = 0;
    for (;;) {
      const page = inspect(reference, state, offset, pages === 0 ? 1_000_000 : undefined).notes!;
      expect(page.sha256).toBe(mathDigest(notes));
      expect(page.bytes).toBe(Buffer.byteLength(notes));
      expect(page.totalCharacters).toBe(Array.from(notes).length);
      expect(Array.from(page.text).length).toBeLessThanOrEqual(16000);
      expect(page.text).not.toMatch(/^[\uDC00-\uDFFF]|[\uD800-\uDBFF]$/u);
      reconstructed += page.text;
      pages++;
      if (page.nextOffset === undefined) {
        expect(page.truncated).toBe(false);
        break;
      }
      expect(page.truncated).toBe(true);
      expect(page.nextOffset).toBe(offset + 16000);
      offset = page.nextOffset;
    }
    expect(pages).toBeGreaterThan(2);
    expect(reconstructed).toBe(notes);
    expect(inspect(reference, state, 1, 3).notes?.text).toBe(Array.from(notes).slice(1, 4).join(''));
  });

  it('keeps the summary when notes are absent', () => {
    const { reference, state, summary } = fixture(undefined, 'interrupted');
    expect(inspect(reference, state)).toMatchObject({
      summary,
      status: 'interrupted',
      notes: null,
      advisory: true,
      originalProblemAcceptance: 'not-assessed',
    });
  });

  it('distinguishes an empty note from a missing note', () => {
    const { reference, state } = fixture('');
    expect(inspect(reference, state).notes).toEqual({
      file: 'RESEARCH.md',
      sha256: mathDigest(''),
      bytes: 0,
      text: '',
      offset: 0,
      truncated: false,
      totalCharacters: 0,
    });
  });

  it.each(['runId', 'environmentDigest', 'receiptDigest'] as const)('rejects a changed %s binding', key => {
    const { reference, state } = fixture('Frozen notes.\n');
    const changed = { ...state, problem: { ...state.problem } };
    if (key === 'receiptDigest') changed.problem.receiptDigest = mathDigest('different-receipt');
    else changed[key] = key === 'runId' ? 'different-run' : mathDigest('different-environment');
    expect(() => inspect(reference, changed)).toThrow('math_agent_team_research_identity_changed');
  });

  it('rejects modified content and the notes hash even after re-addressing the record', () => {
    const { reference, state } = fixture('Frozen notes.\n');
    const record = JSON.parse(fs.readFileSync(reference.path, 'utf8'));
    record.summary = 'A changed summary.';
    rewrite(reference.path, record);
    expect(() => inspect(reference, state)).toThrow('math_agent_team_research_artifact_changed');
    record.notes.text = 'Changed frozen notes.';
    const { id: _id, ...payload } = record;
    record.id = mathDigest(canonicalMathJson(payload));
    const forged = { ...reference, id: record.id, path: path.join(path.dirname(reference.path), `${record.id}.json`) };
    fs.writeFileSync(forged.path, canonicalMathJson(record));
    expect(() => inspect(forged, state)).toThrow('math_agent_team_research_artifact_changed');
    record.notes.sha256 = mathDigest(record.notes.text);
    record.notes.bytes++;
    const { id: _newId, ...changedPayload } = record;
    record.id = mathDigest(canonicalMathJson(changedPayload));
    const badSize = { ...reference, id: record.id, path: path.join(path.dirname(reference.path), `${record.id}.json`) };
    fs.writeFileSync(badSize.path, canonicalMathJson(record));
    expect(() => inspect(badSize, state)).toThrow('math_agent_team_research_artifact_changed');
  });

  it.each(['id', 'agentId', 'taskId', 'commit'] as const)('rejects a changed reference %s', key => {
    const { reference, state } = fixture('Frozen notes.\n');
    const changed = {
      ...reference,
      [key]: key === 'id' ? mathDigest('another-id') : key === 'commit' ? 'b'.repeat(40) : 'other',
    };
    expect(() => inspect(changed, state)).toThrow('math_agent_team_research_reference_changed');
  });

  it('rejects invalid page bounds', () => {
    const { reference, state } = fixture('Frozen notes.\n');
    expect(() => inspect(reference, state, -1)).toThrow();
    expect(() => inspect(reference, state, 0.5)).toThrow();
    expect(() => inspect(reference, state, 0, 0)).toThrow();
    expect(() => inspect(reference, state, 0, Infinity)).toThrow();
    expect(inspect(reference, state, 1000).notes).toMatchObject({ text: '', offset: 1000, truncated: false });
  });
});
