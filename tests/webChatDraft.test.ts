import './helpers/workbenchDraftRuntime';
import { expect, it, vi } from 'vitest';
import {
  decodeChatDraft,
  editableChatSettings,
  encodeChatDraft,
  historicalChatSettings,
  readEditedProblemId,
  type ChatDraftSettings,
} from '../apps/web/client/chatDraft';
import {
  decodeLibraryReferences,
  libraryReferenceId,
  withLibraryReferences,
  type ChatLibraryReference,
} from '../apps/web/client/chatReference';
import type { WebFormalization } from '../apps/web/formalizationTypes';
import { SubmissionIdentity } from '../apps/web/client/submissionIdentity';
import { automaticExplanationSettings } from '../apps/web/client/automaticExplanation';

const settings: ChatDraftSettings = {
  providerId: 'openai',
  model: 'chosen-model',
  environment: 'standard',
  effort: 'low',
  participation: 'automatic',
  maxRunSeconds: 120,
  maxTotalTokens: 20_000,
  research: { maxRunSeconds: 60, maxTotalTokens: 15_000, maxTurns: 2 },
};

it('restores recorded historical execution settings instead of new-task defaults', () => {
  const formalization: WebFormalization = {
    id: 'formal-1',
    original: 'Original problem',
    model: 'original-model',
    providerId: 'original-provider',
    environment: 'standard',
    effort: 'high',
    humanReview: true,
    maxRunSeconds: 120,
    maxTotalTokens: 20_000,
    research: { maxRunSeconds: 180, maxTotalTokens: 30_000, maxTurns: 3 },
    status: 'confirmed',
    createdAt: '2026-11-11',
    updatedAt: '2026-11-11',
  };
  const restored = historicalChatSettings(formalization, undefined, {
    ...settings,
    environment: 'mathlib',
    maxTotalTokens: 400_000,
  });
  expect(restored).toEqual({
    providerId: 'original-provider',
    model: 'original-model',
    environment: 'standard',
    effort: 'high',
    participation: 'guided',
    maxRunSeconds: 120,
    maxTotalTokens: 20_000,
    research: { maxRunSeconds: 180, maxTotalTokens: 30_000, maxTurns: 3 },
  });
  expect(decodeChatDraft(encodeChatDraft({ text: formalization.original, settings: restored }))).toEqual({
    text: formalization.original,
    settings: restored,
  });
  expect(restored.research).not.toBe(formalization.research);
});

it('keeps explicit unlimited historical budgets and uses fallback only for missing older fields', () => {
  const formalization: WebFormalization = {
    id: 'formal-old',
    original: 'Old problem',
    model: 'older-model',
    environment: 'standard',
    effort: 'low',
    maxRunSeconds: 0,
    maxTotalTokens: 0,
    humanReview: false,
    status: 'confirmed',
    createdAt: '',
    updatedAt: '',
  };
  expect(historicalChatSettings(formalization, undefined, settings)).toEqual({
    ...settings,
    model: 'older-model',
    participation: 'automatic',
    maxRunSeconds: 0,
    maxTotalTokens: 0,
  });
});

it('preserves separate proof effort in new drafts and retains legacy effort when no proof field was stored', () => {
  const separate = { ...settings, effort: 'high' as const, researchEffort: 'max' as const };
  expect(decodeChatDraft(encodeChatDraft({ text: 'new task', settings: separate }))).toEqual({
    text: 'new task',
    settings: separate,
  });
  const formalization: WebFormalization = {
    id: 'separate',
    original: 'new task',
    model: settings.model,
    environment: 'standard',
    effort: 'high',
    researchEffort: 'max',
    status: 'confirmed',
    createdAt: '',
    updatedAt: '',
  };
  expect(historicalChatSettings(formalization, undefined, settings)).toMatchObject({
    effort: 'high',
    researchEffort: 'max',
  });
  const { researchEffort: _proof, ...legacy } = formalization;
  expect(historicalChatSettings(legacy, undefined, separate)).toMatchObject({ effort: 'high' });
  expect(historicalChatSettings(legacy, undefined, separate)).not.toHaveProperty('researchEffort');
});

it('preserves an explicit automatic-explanation choice and language through draft and historical replay', () => {
  const selected = { ...settings, autoExplain: false, explanationLanguage: 'en' as const };
  expect(decodeChatDraft(encodeChatDraft({ text: 'Saved original', settings: selected }))).toEqual({
    text: 'Saved original',
    settings: selected,
  });
  const formalization: WebFormalization = {
    id: 'original',
    original: 'Saved original',
    model: settings.model,
    environment: 'standard',
    effort: settings.effort,
    autoExplain: false,
    explanationLanguage: 'en',
    status: 'confirmed',
    createdAt: '',
    updatedAt: '',
  };
  expect(
    historicalChatSettings(formalization, undefined, { ...settings, autoExplain: true, explanationLanguage: 'zh' }),
  ).toMatchObject({ autoExplain: false, explanationLanguage: 'en' });
  for (const invalid of [{ autoExplain: 'false' }, { explanationLanguage: 'fr' }]) {
    expect(
      decodeChatDraft(
        JSON.stringify({
          schema: 'theorem-os.chat-draft.v1',
          text: 'Keep original',
          settings: { ...settings, ...invalid },
        }),
      ),
    ).toEqual({ text: 'Keep original' });
  }
});

it('uses the interface language for new work and preserves omitted fields in an uncertain older request', async () => {
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => {
      values.set(key, value);
    },
    removeItem: (key: string) => {
      values.delete(key);
    },
  };
  expect(automaticExplanationSettings({}, 'en')).toEqual({ autoExplain: true, explanationLanguage: 'en' });
  const old = { ...settings, original: 'Pending original', solve: true, apiKey: 'not-saved' };
  const first = new SubmissionIdentity(storage, 'legacy'),
    id = await first.prepare(old);
  const replay = new SubmissionIdentity(storage, 'legacy');
  const restored = decodeChatDraft(encodeChatDraft({ text: old.original, settings })).settings!;
  expect(
    await replay.prepare({ ...old, ...automaticExplanationSettings(restored, 'en', replay.unresolved), apiKey: '' }),
  ).toBe(id);
  const explicit = { ...old, autoExplain: false, explanationLanguage: 'zh' as const };
  const explicitId = await first.prepare(explicit);
  expect(
    await new SubmissionIdentity(storage, 'legacy').prepare({
      ...explicit,
      ...automaticExplanationSettings(explicit, 'en', true),
      apiKey: '',
    }),
  ).toBe(explicitId);
});

it('retains exact draft text and selected budgets while projecting out credentials', () => {
  const draft = {
    text: '  Original statement\nSecond line.\n',
    settings: { ...settings, apiKey: 'never-save-this-key' },
  };
  const encoded = encodeChatDraft(draft);
  expect(encoded).not.toContain('never-save-this-key');
  expect(decodeChatDraft(encoded)).toEqual({ text: draft.text, settings });
  for (const text of ['plain original', '{"a":"valid JSON original"}', '  \ntext\n'])
    expect(decodeChatDraft(text)).toEqual({ text });
});

it('retains one recoverable original with its settings while excluding nested backups and credentials', () => {
  const backup = {
    text: '  原题 $n+0=n$\n第二行\n',
    settings: { ...settings, apiKey: 'backup-secret' },
    originalBackup: { text: 'must-not-chain' },
    apiKey: 'other-secret',
  };
  const encoded = encodeChatDraft({ text: 'A selected example', settings, originalBackup: backup });
  expect(encoded).not.toContain('secret');
  expect(encoded).not.toContain('must-not-chain');
  expect(decodeChatDraft(encoded)).toEqual({
    text: 'A selected example',
    settings,
    originalBackup: { text: backup.text, settings },
  });
  expect(
    decodeChatDraft(
      JSON.stringify({ schema: 'theorem-os.chat-draft.v1', text: 'Still editable', originalBackup: { text: 42 } }),
    ),
  ).toEqual({ text: 'Still editable' });
});

it('restores guidance to the exact run and task version together with an independently pending question', () => {
  const draft = {
    text: '尚未发送的讨论草稿',
    settings,
    guidanceDraft: {
      text: '新的指导草稿',
      active: false,
      runId: 'run-a',
      taskRef: { id: 'goal', version: 'goal-v1' },
      apiKey: 'secret-guidance-key',
    },
    pendingMessage: { requestId: 'send-1', text: '原来尚未确认的问题', apiKey: 'secret-message-key' },
  };
  const encoded = encodeChatDraft(draft);
  expect(encoded).not.toContain('secret');
  expect(decodeChatDraft(encoded)).toEqual({
    text: draft.text,
    settings,
    guidanceDraft: {
      text: draft.guidanceDraft.text,
      active: false,
      runId: 'run-a',
      taskRef: { id: 'goal', version: 'goal-v1' },
    },
    pendingMessage: { requestId: 'send-1', text: draft.pendingMessage.text },
  });
});

it('moves a saved shared-editor draft into guidance without moving the independently pending question', () => {
  const pendingMessage = { requestId: 'send-1', text: 'Pending discussion' };
  const text = '  Saved guidance\n';
  for (const destination of [{ runId: 'run-a' }, { runId: 'run-b', taskRef: { id: 'goal', version: 'goal-v1' } }]) {
    const legacy = JSON.stringify({
      schema: 'theorem-os.chat-draft.v1',
      text,
      settings,
      guidance: destination,
      pendingMessage,
    });
    const migratePosition = vi.fn();
    const restored = decodeChatDraft(legacy, migratePosition);
    expect(restored).toEqual({
      text: '',
      settings,
      pendingMessage,
      guidanceDraft: { text, active: true, ...destination },
    });
    expect(migratePosition).toHaveBeenCalledTimes(1);
    migratePosition.mockClear();
    expect(decodeChatDraft(encodeChatDraft(restored), migratePosition)).toEqual(restored);
    expect(migratePosition).not.toHaveBeenCalled();
  }
});

it('reopens an unconfirmed guidance send with the original task, observation and separate editable text', () => {
  const pendingGuidance = {
    runId: 'run-a',
    input: {
      id: 'guidance-1',
      text: 'Use the frozen observation.\n',
      recipient: { kind: 'task' as const, id: 'goal' },
      taskRef: { id: 'goal', version: 'goal-v1' },
      observationRef: { sequence: 4, stateDigest: 'a'.repeat(64) },
    },
    draft: { text: '  原来的指导\n', locale: 'zh' as const },
  };
  const guidanceDraft = {
    text: '刷新前编辑的新指导',
    active: true,
    runId: 'run-a',
    taskRef: { id: 'goal', version: 'goal-v2' },
  };
  const text = '  讨论草稿\ud800\n';
  const raw = encodeChatDraft({ text, guidanceDraft, pendingGuidance });
  expect(decodeChatDraft(raw)).toEqual({ text, guidanceDraft, pendingGuidance });
  const saved = JSON.parse(raw);
  saved.pendingGuidance.input.recipient.id = 'other-goal';
  expect(decodeChatDraft(JSON.stringify(saved))).toEqual({ text, guidanceDraft });
  expect(decodeChatDraft(text)).toEqual({ text });
});

it('discards incomplete task references and invalid pending sends without losing the typed draft', () => {
  for (const guidance of [
    { runId: '' },
    { runId: 'run-a', taskRef: { id: 'goal' } },
    { runId: 'run-a', taskRef: { id: 'goal', version: 1 } },
  ]) {
    expect(decodeChatDraft(JSON.stringify({ schema: 'theorem-os.chat-draft.v1', text: '保留', guidance }))).toEqual({
      text: '保留',
    });
  }
  for (const pendingMessage of [
    { requestId: 'bad/id', text: 'old' },
    { requestId: 'send-1', text: '' },
    { requestId: 'send-1', text: 'x'.repeat(4001) },
  ]) {
    expect(
      decodeChatDraft(JSON.stringify({ schema: 'theorem-os.chat-draft.v1', text: '保留', pendingMessage })),
    ).toEqual({ text: '保留' });
  }
});

it('keeps library references separate from exact question text and deduplicates by pinned identity across languages', () => {
  const reference: ChatLibraryReference = {
    catalogDigest: 'a'.repeat(64),
    file: 'Library.lean',
    declaration: 'Library.bound',
    title: { zh: '有限求和', en: 'Finite sums' },
    summary: { zh: '给出有限和的界。', en: 'Bounds a finite sum.' },
    expression: '∑ i, w i ≤ c',
    type: 'theorem bound (w : ι → ℝ) : ∑ i, w i ≤ c',
    import: 'import Library',
    source: 'https://example.invalid/library.html?catalogDigest=pinned',
    conditions: [{ expression: '[Fintype ι]', meaning: { zh: '索引类型有限', en: 'finite index type' } }],
    context: ['variable {ι : Type*} [Fintype ι]'],
  };
  const question = '  Keep this question.\n  ';
  const stored = encodeChatDraft({
    text: question,
    settings,
    references: [{ ...reference, apiKey: 'never-save-this-key' } as ChatLibraryReference, reference],
  });
  expect(stored).not.toContain('never-save-this-key');
  const restored = decodeChatDraft(stored);
  expect(restored.text).toBe(question);
  expect(restored.references).toEqual([reference]);
  expect(libraryReferenceId(reference)).toBe(
    libraryReferenceId({ ...reference, title: { zh: '另一标题', en: 'Another title' } }),
  );
  for (const language of ['zh', 'en'] as const) {
    const sent = withLibraryReferences(question, restored.references!, language);
    expect(sent.startsWith(question)).toBe(true);
    for (const expected of [
      reference.type,
      '[Fintype ι]',
      reference.source,
      reference.catalogDigest,
      `#check @${reference.declaration}`,
    ])
      expect(sent).toContain(expected);
  }
  expect(withLibraryReferences(question, [], 'zh')).toBe(question);
  expect(decodeLibraryReferences([{ ...reference, source: 'javascript:alert(1)' }])).toEqual([]);
});

it('recognizes separate edited-problem draft routes without treating arbitrary URL text as a storage key', () => {
  expect(readEditedProblemId(new URLSearchParams({ editProblem: 'recorded-task-123' }))).toBe('recorded-task-123');
  expect(readEditedProblemId(new URLSearchParams({ editProblem: '../home' }))).toBe('');
});

it('uses the shared environment for an editable original without rewriting historical settings', () => {
  expect(editableChatSettings(settings)).toEqual({ ...settings, environment: 'mathlib' });
  expect(editableChatSettings(settings, true)).toBe(settings);
  expect(decodeChatDraft(encodeChatDraft({ text: 'old original', settings })).settings?.environment).toBe('standard');
});

it('recovers a natural submission across refresh without retaining the key or statement in its identity', async () => {
  const values = new Map<string, string>();
  const storage = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => {
      values.set(key, value);
    },
    removeItem: (key: string) => {
      values.delete(key);
    },
  };
  const input = { original: 'Private mathematical statement', apiKey: 'never-save-this-key', solve: true, ...settings };
  const first = new SubmissionIdentity(storage, 'natural.alice'),
    id = await first.prepare(input);
  const refreshed = new SubmissionIdentity(storage, 'natural.alice');
  expect(refreshed.unresolved).toBe(true);
  expect(editableChatSettings(settings, refreshed.unresolved).environment).toBe('standard');
  expect(
    await refreshed.prepare({ ...input, ...editableChatSettings(settings, refreshed.unresolved), apiKey: '' }),
  ).toBe(id);
  expect(await refreshed.prepare({ ...input, apiKey: '' })).toBe(id);
  const { maxRunSeconds, maxTotalTokens, maxTurns } = input.research;
  expect(await refreshed.prepare({ ...input, research: { maxTurns, maxTotalTokens, maxRunSeconds } })).toBe(id);
  expect(JSON.stringify([...values])).not.toContain(input.apiKey);
  expect(JSON.stringify([...values])).not.toContain(input.original);
  expect(await new SubmissionIdentity(storage, 'natural.bob').prepare(input)).not.toBe(id);
  expect(await new SubmissionIdentity(storage, 'lean.alice').prepare(input)).not.toBe(id);
  refreshed.clear(id);
  expect(refreshed.unresolved).toBe(false);
  expect(await refreshed.prepare(input)).not.toBe(id);
});
