import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { describe, expect, it } from 'vitest';
import { campaignRecords } from '../docs/web/campaignCatalog';
import { archiveIndex } from '../docs/web/catalog';
import type { ResearchProjectDetail } from '../apps/web/researchProjectTypes';
import { archiveReadingReturn, readProofReadingPosition } from '../docs/web/proofReadingLocation';
import { proofReadingContexts } from '../docs/web/proofReadingContext';
import { renderProofSolution } from '../docs/web/proofSolution';
import {
  archiveProblemDraftHref,
  clearResearchProblemDraft,
  loadResearchProblemDraft,
  projectProblemDraftHref,
  readResearchProblemDraft,
  researchProblemDraftHref,
} from '../apps/web/client/researchProblemDraft';

const root = path.resolve(import.meta.dirname, '..');
const hash = (text: string) => createHash('sha256').update(text).digest('hex');
const currentHref = 'https://workbench.example/?archiveProblem=example';

describe('explicit problem-to-draft handoff', () => {
  const records = campaignRecords(root).records;
  const index = archiveIndex({
    schema: 'theoremos.public-archive.v1',
    repository: '',
    archiveRevision: '',
    snapshotAt: '',
    records,
  });

  it('pins archive and project links to source identities and clears only handoff parameters', () => {
    const archive = { kind: 'archive' as const, id: 'openai_triangle_face', sourceDigest: 'a'.repeat(64) };
    expect(readResearchProblemDraft(new URL(researchProblemDraftHref(archive), currentHref).searchParams)).toEqual(
      archive,
    );
    const project = { kind: 'project' as const, id: 'project-1', version: 'statement-1', sourceDigest: 'b'.repeat(64) };
    expect(projectProblemDraftHref(project.id, { id: project.version, sourceDigest: project.sourceDigest })).toBe(
      researchProblemDraftHref(project),
    );
    expect(readResearchProblemDraft(new URL(researchProblemDraftHref(project), currentHref).searchParams)).toEqual(
      project,
    );
    const parameters = new URLSearchParams({
      chat: 'preserved-chat',
      libraryModule: 'preserved-reference',
      archiveProblem: archive.id,
      archiveSource: archive.sourceDigest,
      archiveReading: '/classics/archive.html',
      archiveFocus: 'proof-source-target-1',
    });
    clearResearchProblemDraft(parameters);
    expect([...parameters]).toEqual([
      ['chat', 'preserved-chat'],
      ['libraryModule', 'preserved-reference'],
    ]);
    expect(readResearchProblemDraft(parameters)).toBeUndefined();
    expect(archiveProblemDraftHref({ id: archive.id, sources: [] }, '../')).toBeUndefined();
  });

  it('quotes the selected mathematical step from the accepted reading asset while preserving the original problem identity', async () => {
    const records = campaignRecords(root).records;
    const record = records.find(record => record.id === 'openai_triangle_face')!,
      original = record.sources.find(source => source.name === 'Challenge.lean')!;
    const index = archiveIndex({
      schema: 'theoremos.public-archive.v1',
      repository: '',
      archiveRevision: '',
      snapshotAt: '',
      records,
    });
    const context = proofReadingContexts(record, record.process!)!,
      anchor = Object.keys(context.positions)[1];
    expect(context.positions[anchor].uses).toEqual(
      expect.arrayContaining(['OAI.TriangleFace198.not_crosses_inr', 'OAI.TriangleFace198.crosses_inl_iff']),
    );
    expect(context.positions[anchor].uses).not.toContain('OAI.TriangleFace198.cutMass_triangleVertices');
    const reading = new URL('/classics/archive.html', currentHref);
    reading.hash = new URLSearchParams({
      proof: record.id,
      tab: 'reading',
      reading: anchor,
      readingSha: context.proofSha256,
    }).toString();
    const reference = {
      kind: 'archive' as const,
      id: record.id,
      sourceDigest: original.sha256,
      focusAnchor: anchor,
      readingUrl: reading.href,
    };
    expect(readResearchProblemDraft(new URL(researchProblemDraftHref(reference), currentHref).searchParams)).toEqual(
      reference,
    );
    const requests: string[] = [];
    const reader = {
      json: async <T>(url: string) => {
        requests.push(url);
        return (url === '/classics/data/index.json' ? index : context) as T;
      },
      text: async () => original.code,
      currentHref,
      locale: 'zh' as const,
    };
    const identities: string[] = [];
    for (const locale of ['zh', 'en'] as const) {
      const candidate = await loadResearchProblemDraft(reference, { ...reader, locale });
      identities.push(candidate.draftId);
      const selected = context.positions[anchor];
      expect(candidate.focus?.title).toBe(selected.title[locale]);
      expect(candidate.focus?.text).toContain(selected.claim[locale]);
      expect(candidate.focus?.text).toContain(selected.derivation![0].statement[locale]);
      expect(candidate.focus?.uses).toEqual(selected.uses);
      expect(candidate.text).toContain(candidate.focus!.text);
      expect(candidate.sourceDigest).toBe(original.sha256);
      expect(candidate.source).toBe(original.code);
      expect(new URLSearchParams(new URL(candidate.sourceUrl).hash.slice(1)).get('reading')).toBe(anchor);
      expect(Buffer.byteLength(candidate.text)).toBeLessThanOrEqual(32_768);
    }
    expect(identities[0]).toMatch(/^research-[a-f0-9]{64}$/u);
    expect(identities[1]).toBe(identities[0]);
    const whole = await loadResearchProblemDraft({ ...reference, focusAnchor: undefined }, reader);
    expect(whole.draftId).not.toBe(identities[0]);
    expect(requests.some(url => url.startsWith(`/classics/data/reading/${record.id}.json`))).toBe(true);
    await expect(
      loadResearchProblemDraft({ ...reference, focusAnchor: 'proof-derivation-other' }, reader),
    ).rejects.toThrow('所选步骤与当前验收证明不一致');
    await expect(
      loadResearchProblemDraft(reference, {
        ...reader,
        json: async <T>(url: string) =>
          (url === '/classics/data/index.json' ? index : { ...context, proofSha256: 'a'.repeat(64) }) as T,
      }),
    ).rejects.toThrow('所选步骤暂不可用');
  });

  it('quotes source declaration conditions and dependencies rather than URL-supplied text', async () => {
    const records = campaignRecords(root).records;
    const record = records.find(record => record.campaign!.target === 'ThreeStateTreeClauses')!,
      original = record.sources.find(source => source.name === 'Challenge.lean')!;
    const index = archiveIndex({
      schema: 'theoremos.public-archive.v1',
      repository: '',
      archiveRevision: '',
      snapshotAt: '',
      records,
    });
    // Source declarations are the fallback layout; a curated walkthrough publishes different anchors.
    const process = { ...structuredClone(record.process!), walkthrough: undefined };
    const context = proofReadingContexts(record, process)!,
      anchor = 'proof-source-target-1';
    expect(renderProofSolution(record, process, 'en')).toContain(`id="${anchor}"`);
    expect(context.positions[anchor]).toBeDefined();
    const reading = new URL('/classics/archive.html', currentHref);
    reading.hash = new URLSearchParams({
      proof: record.id,
      tab: 'reading',
      reading: anchor,
      readingSha: context.proofSha256,
    }).toString();
    const candidate = await loadResearchProblemDraft(
      { kind: 'archive', id: record.id, sourceDigest: original.sha256, readingUrl: reading.href, focusAnchor: anchor },
      {
        json: async <T>(url: string) => (url === '/classics/data/index.json' ? index : context) as T,
        text: async () => original.code,
        currentHref,
        locale: 'en',
      },
    );
    expect(candidate.focus?.text).toContain('hlam : Admissible lam');
    for (const name of ['Spin', 'Admissible', 'channelWeight'])
      expect(candidate.focus?.uses).toEqual(
        expect.arrayContaining([expect.stringMatching(new RegExp('\\.' + name + '$', 'u'))]),
      );
    const helperAnchor = Object.keys(context.positions).find(key => context.positions[key].title.en.endsWith('.Spin'))!;
    expect(context.positions[helperAnchor].definition).toBe('abbrev Spin := Fin 3');
    reading.hash = new URLSearchParams({
      proof: record.id,
      tab: 'reading',
      reading: helperAnchor,
      readingSha: context.proofSha256,
    }).toString();
    const definition = await loadResearchProblemDraft(
      {
        kind: 'archive',
        id: record.id,
        sourceDigest: original.sha256,
        readingUrl: reading.href,
        focusAnchor: helperAnchor,
      },
      {
        json: async <T>(url: string) => (url === '/classics/data/index.json' ? index : context) as T,
        text: async () => original.code,
        currentHref,
        locale: 'en',
      },
    );
    expect(definition.focus?.text).toContain('```lean\nabbrev Spin := Fin 3\n```');
  });

  it('returns to the original accepted reading step and directory without allowing the handoff to choose a different source', async () => {
    const record = records.find(record => record.id === 'openai_triangle_face')!;
    const original = record.sources.find(source => source.name === 'Challenge.lean')!;
    const directory = `/theorems.html?collection=solved&q=triangle&field=Combinatorial+optimization&sort=title&offset=14#problem-${record.id}`;
    const reading = new URL('/classics/en/archive.html', currentHref);
    reading.hash = new URLSearchParams({
      proof: record.id,
      tab: 'reading',
      reading: 'proof-derivation-take-the-slice-of-the-hull',
      readingSha: record.campaign!.proofSha256,
      return: directory,
      run: 'historical-run',
      code: 'source',
    }).toString();
    const reference = {
      kind: 'archive' as const,
      id: record.id,
      sourceDigest: original.sha256,
      readingUrl: reading.href,
    };
    const roundTrip = readResearchProblemDraft(new URL(researchProblemDraftHref(reference), currentHref).searchParams)!;
    expect(roundTrip).toEqual(reference);
    const candidate = await loadResearchProblemDraft(roundTrip, {
      json: async <T>() => index as T,
      text: async () => original.code,
      currentHref,
      locale: 'zh',
    });
    expect(candidate.source).toBe(original.code);
    expect(candidate.sourceDigest).toBe(original.sha256);
    const destination = new URL(candidate.sourceUrl),
      parameters = new URLSearchParams(destination.hash.slice(1));
    expect(destination.pathname).toBe('/classics/en/archive.html');
    expect(parameters.get('proof')).toBe(record.id);
    expect(parameters.get('tab')).toBe('reading');
    expect(parameters.get('reading')).toBe('proof-derivation-take-the-slice-of-the-hull');
    expect(parameters.get('readingSha')).toBe(record.campaign!.proofSha256);
    expect(parameters.get('return')).toBe(directory);
    expect(parameters.has('run')).toBe(false);
    expect(parameters.has('code')).toBe(false);
    expect(candidate.text).toContain(candidate.sourceUrl);
    for (const invalid of [
      'https://evil.example/classics/en/archive.html' + reading.hash,
      'https://user:password@workbench.example/classics/en/archive.html' + reading.hash,
      '/theorems.html' + reading.hash,
      '/classics/data/proofs/openai_triangle_face/Submission.lean' + reading.hash,
      '/classics/archive.html#proof=other&tab=reading',
      '/classics/archive.html#proof=openai_triangle_face&tab=process',
      'javascript:alert(1)',
    ])
      expect(
        archiveReadingReturn(invalid, record.id, currentHref, record.campaign!.proofSha256),
        invalid,
      ).toBeUndefined();
    const stale = new URL(reading);
    stale.hash = new URLSearchParams({
      proof: record.id,
      tab: 'reading',
      reading: 'proof-source-helper-1',
      readingSha: 'a'.repeat(64),
      return: directory,
    }).toString();
    const safeStale = new URL(archiveReadingReturn(stale.href, record.id, currentHref, record.campaign!.proofSha256)!);
    const staleParameters = new URLSearchParams(safeStale.hash.slice(1));
    expect(staleParameters.has('reading')).toBe(false);
    expect(staleParameters.has('readingSha')).toBe(false);
    expect(staleParameters.get('return')).toBe(directory);
    const externalReturn = new URL(reading);
    externalReturn.hash = new URLSearchParams({
      proof: record.id,
      tab: 'reading',
      return: 'https://evil.example/theorems.html?collection=solved',
    }).toString();
    expect(
      new URLSearchParams(
        new URL(
          archiveReadingReturn(externalReturn.href, record.id, currentHref, record.campaign!.proofSha256)!,
        ).hash.slice(1),
      ).has('return'),
    ).toBe(false);
  });

  it('only accepts bounded step and declaration anchors pinned to a proof digest', () => {
    for (const anchor of ['proof-derivation-label-and-extend', 'proof-source-target-2', 'proof-source-helper-17'])
      expect(readProofReadingPosition(new URLSearchParams({ reading: anchor, readingSha: 'a'.repeat(64) }))).toEqual({
        anchor,
        proofSha: 'a'.repeat(64),
      });
    for (const anchor of [
      'global-review',
      'proof-source-helper-0',
      'proof-derivation-../../other',
      'proof-derivation-' + 'x'.repeat(201),
    ])
      expect(
        readProofReadingPosition(new URLSearchParams({ reading: anchor, readingSha: 'a'.repeat(64) })),
      ).toBeUndefined();
    expect(
      readProofReadingPosition(new URLSearchParams({ reading: 'proof-source-target-1', readingSha: 'changed' })),
    ).toBeUndefined();
  });

  it('reads all 18 original statements from fixed archive files and never reuses the accepted proof as a new input', async () => {
    const requests: string[] = [];
    const json = async <T>(url: string) => {
      requests.push(url);
      expect(url).toBe('/classics/data/index.json');
      return index as T;
    };
    const text = async (url: string) => {
      requests.push(url);
      const match = url.match(/^\/classics\/data\/proofs\/([a-z0-9_]+)\/Challenge\.lean$/u);
      expect(match).not.toBeNull();
      return records.find(record => record.id === match![1])!.sources.find(source => source.name === 'Challenge.lean')!
        .code;
    };
    for (const record of records)
      for (const locale of ['zh', 'en'] as const) {
        const original = record.sources.find(source => source.name === 'Challenge.lean')!;
        const href = archiveProblemDraftHref(record, locale === 'en' ? '../../' : '../')!;
        const reference = readResearchProblemDraft(
          new URL(href, `https://workbench.example/classics/${locale === 'en' ? 'en/' : ''}archive.html`).searchParams,
        )!;
        const candidate = await loadResearchProblemDraft(reference, { json, text, currentHref, locale });
        expect(candidate.source).toBe(original.code);
        expect(candidate.sourceDigest).toBe(hash(original.code));
        expect(candidate.title).toBe(locale === 'en' ? record.en!.subtitle : record.subtitle);
        expect(candidate.statement).toBe(locale === 'en' ? record.en!.summary : record.summary);
        expect(candidate.text).toContain(candidate.sourceUrl);
        expect(candidate.text).toContain(original.sha256);
        expect(candidate.text).toContain(`/classics/data/proofs/${record.id}/Challenge.lean`);
        for (const target of record.campaign!.targets) expect(candidate.text).toContain(target);
        if (candidate.sourceIncluded) expect(candidate.text).toContain(original.code);
        else {
          expect(candidate.source).toHaveLength(original.code.length);
          expect(candidate.text).toContain(
            locale === 'zh' ? '完整 Lean 原题较长，保留在上述来源中' : 'The full Lean statement is long',
          );
        }
        expect(Buffer.byteLength(candidate.text)).toBeLessThanOrEqual(32_768);
      }
    expect(records).toHaveLength(18);
    expect(requests).not.toEqual(expect.arrayContaining([expect.stringContaining('Submission.lean')]));
    const manifest = JSON.parse(fs.readFileSync(path.join(root, 'research/openai-math/manifest.json'), 'utf8'));
    for (const record of manifest.records)
      expect(
        hash(
          records.find(item => item.id === record.id)!.sources.find(source => source.name === 'Challenge.lean')!.code,
        ),
      ).toBe(record.files['Challenge.lean']);
  });

  it('rejects a stale archive identity before reading source, and rejects changed source bytes', async () => {
    const source = 'theorem source_goal : True := by sorry\n';
    const record = {
      id: 'openai_goal',
      status: 'locally_verified',
      campaign: { targets: ['source_goal'] },
      sources: [{ name: 'Challenge.lean', sha256: hash(source) }],
    };
    let sourceReads = 0;
    const reader = {
      json: async <T>() => ({ records: [record] }) as T,
      text: async () => {
        sourceReads++;
        return source;
      },
      currentHref,
      locale: 'en' as const,
    };
    await expect(
      loadResearchProblemDraft({ kind: 'archive', id: record.id, sourceDigest: 'f'.repeat(64) }, reader),
    ).rejects.toThrow('version changed');
    expect(sourceReads).toBe(0);
    await expect(
      loadResearchProblemDraft(
        { kind: 'archive', id: record.id, sourceDigest: hash(source) },
        { ...reader, text: async () => source + '-- changed' },
      ),
    ).rejects.toThrow('does not match');
    await expect(
      loadResearchProblemDraft({ kind: 'archive', id: '../outside', sourceDigest: hash(source) }, reader),
    ).rejects.toThrow('incomplete');
  });

  it('uses a permission-checked immutable project version and preserves its full source and environment', async () => {
    const source = 'theorem project_goal : True := by sorry';
    const version = {
      id: 'version-1',
      statement: 'Prove the project goal.',
      source,
      sourceDigest: hash(source),
      environment: 'standard',
      targets: [{ theoremName: 'project_goal', proofPath: 'Main.lean' }],
    };
    const project = { id: 'project-1', title: 'Project goal', versions: [version] } as unknown as ResearchProjectDetail;
    const reference = readResearchProblemDraft(
      new URL(projectProblemDraftHref(project.id, version), currentHref).searchParams,
    )!;
    const reader = {
      json: async <T>(url: string) => {
        expect(url).toBe('/api/research/theorems/project-1');
        return { item: project } as T;
      },
      text: async () => {
        throw new Error('Project source is already in its authorized response');
      },
      currentHref,
      locale: 'en' as const,
    };
    const candidate = await loadResearchProblemDraft(reference, reader);
    expect(candidate).toMatchObject({
      source,
      statement: version.statement,
      environment: 'standard',
      sourceDigest: version.sourceDigest,
      sourceIncluded: true,
    });
    expect(candidate.text).toContain('project_goal');
    expect(candidate.sourceUrl).toContain('id=project-1&version=version-1#statement-versions');
    await expect(
      loadResearchProblemDraft(reference, {
        ...reader,
        json: async () => {
          throw new Error('403 project permission denied');
        },
      }),
    ).rejects.toThrow('403');
    await expect(loadResearchProblemDraft({ ...reference, sourceDigest: 'a'.repeat(64) }, reader)).rejects.toThrow(
      'version is unavailable',
    );
    const changed = structuredClone(project);
    changed.versions[0].source += '\n-- changed';
    await expect(
      loadResearchProblemDraft(reference, { ...reader, json: async <T>() => ({ item: changed }) as T }),
    ).rejects.toThrow('does not match');
  });
});
