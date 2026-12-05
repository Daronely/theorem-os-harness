import './helpers/workbenchDraftRuntime';
import { describe, expect, it } from 'vitest';
import { ResearchDraftStore, researchDraftKey, type ResearchDraftScope } from '../apps/web/client/researchDraftStore';
import { discussionDraftMatches, type DiscussionDraft } from '../apps/web/client/researchDiscussionDraft';

function fixture() {
  const values = new Map<string, string>();
  return {
    values,
    store: new ResearchDraftStore({
      get length() {
        return values.size;
      },
      key: index => [...values.keys()][index] ?? null,
      getItem: key => values.get(key) ?? null,
      setItem: (key, value) => {
        values.set(key, value);
      },
      removeItem: key => {
        values.delete(key);
      },
    }),
  };
}
const scope: ResearchDraftScope = {
  owner: 'alice',
  projectId: 'project-a',
  kind: 'candidate',
  runId: 'run-a',
  statementVersionId: 'statement-a',
  taskId: 'goal',
  taskVersion: 'v1',
  commit: 'commit-a',
};
describe('owner-isolated human drafts', () => {
  it('reads older browser keys and excludes a misplaced or malformed record', () => {
    const { store, values } = fixture();
    const savedScope: ResearchDraftScope = {
      owner: 'alice',
      kind: 'issue-reply',
      runId: 'run 我 🙂',
      issueId: 'issue-one',
      issueRevision: 0,
      threadId: 'thread/one',
      purpose: 'comment',
      localRevision: 'backup+one',
      draftKey: 'draft one',
    };
    const oldKey =
      'theoremos:human-draft:v1:' +
      encodeURIComponent(
        JSON.stringify([
          'alice',
          '',
          'issue-reply',
          '',
          'run 我 🙂',
          '',
          '',
          '',
          'issue-one',
          0,
          '',
          'thread/one',
          'comment',
          'backup+one',
          'draft one',
        ]),
      );
    const saved = {
      schema: 'theorem-os.human-draft.v1',
      scope: savedScope,
      value: { text: 'Previously saved draft' },
      summary: 'Previous',
      updatedAt: '2026-11-09T00:00:00.000Z',
    };
    values.set(oldKey, JSON.stringify(saved));
    values.set(researchDraftKey({ ...savedScope, owner: 'bob' }), JSON.stringify(saved));
    values.set(researchDraftKey({ ...savedScope, owner: 'charlie' }), '{');
    expect(researchDraftKey(savedScope)).toBe(oldKey);
    expect(store.list('alice', '', 'issue-reply')).toEqual([saved]);
    expect(store.list('bob', '', 'issue-reply')).toEqual([]);
  });
  it('restores the exact frozen baseline and separates owners, projects, commits and task versions', () => {
    const { store, values } = fixture(),
      value = {
        source: 'edited source',
        baseSource: { source: 'old baseline', commit: 'commit-a' },
        baseObservation: { sequence: 1, stateDigest: 'old-digest' },
      };
    store.save(scope, value, 'Alice draft');
    store.save({ ...scope, owner: 'bob' }, { source: 'private Bob source' }, 'Bob draft');
    store.save({ ...scope, projectId: 'project-b' }, { source: 'another project' }, 'Project B');
    store.save({ ...scope, taskVersion: 'v2', commit: 'commit-b' }, { source: 'next source' }, 'Next baseline');
    expect(values.size).toBe(4);
    const drafts = store.list<typeof value>('alice', 'project-a', 'candidate');
    expect(drafts).toHaveLength(2);
    expect(drafts.find(item => item.scope.commit === 'commit-a')?.value).toEqual(value);
    expect(JSON.stringify(drafts)).not.toContain('private Bob source');
    expect(JSON.stringify(drafts)).not.toContain('another project');
    store.remove(scope);
    expect(store.list('bob', 'project-a', 'candidate')).toHaveLength(1);
  });
  it('does not discard newer edits when an earlier request succeeds', () => {
    const { store } = fixture(),
      submitted = store.save(scope, { source: 'submitted' }, 'Submitted');
    store.save(scope, { source: 'new edits during request' }, 'New work');
    store.removeIfUnchanged(submitted);
    expect(store.list<{ source: string }>('alice', 'project-a', 'candidate')[0].value.source).toBe(
      'new edits during request',
    );
    const current = store.list('alice', 'project-a', 'candidate')[0];
    store.removeIfUnchanged(current);
    expect(store.list('alice', 'project-a', 'candidate')).toEqual([]);
  });
  it('isolates issue replies by exact revision and reports storage failures', () => {
    const { store } = fixture();
    store.save(
      { ...scope, kind: 'issue-reply', issueId: 'issue-1', issueRevision: 2 },
      { text: 'original reply' },
      'Original',
    );
    store.save(
      { ...scope, kind: 'issue-reply', issueId: 'issue-1', issueRevision: 3 },
      { text: 'new revision' },
      'New',
    );
    expect(store.list('alice', 'project-a', 'issue-reply')).toHaveLength(2);
    const blocked = new ResearchDraftStore({
      length: 0,
      key: () => null,
      getItem: () => null,
      setItem: () => {
        throw new Error('Quota exceeded');
      },
      removeItem: () => {},
    });
    expect(() => blocked.save(scope, { source: 'work' }, 'Draft')).toThrow('Quota exceeded');
  });
  it('restores discussion content and visibility for its account and exact statement while preserving other versions', () => {
    const { store, values } = fixture();
    const discussionScope: ResearchDraftScope = {
      owner: 'alice',
      projectId: 'project-a',
      kind: 'discussion',
      statementVersionId: 'statement-a',
    };
    const value: DiscussionDraft = {
      text: 'Explain the missing induction step',
      visibility: 'public',
      baseline: { statementVersionId: 'statement-a', sourceDigest: 'digest-a' },
    };
    const submitted = store.save(discussionScope, value, value.text);
    store.save(
      { ...discussionScope, statementVersionId: 'statement-b' },
      {
        ...value,
        text: 'A different statement',
        baseline: { statementVersionId: 'statement-b', sourceDigest: 'digest-b' },
      },
      'Version B',
    );
    store.save(
      { ...discussionScope, owner: 'bob' },
      { ...value, text: 'Bob private discussion', visibility: 'members' },
      'Bob',
    );
    store.save({ ...discussionScope, projectId: 'project-b' }, { ...value, text: 'Another project' }, 'Project B');
    const reloaded = new ResearchDraftStore({
      get length() {
        return values.size;
      },
      key: index => [...values.keys()][index] ?? null,
      getItem: key => values.get(key) ?? null,
      setItem: (key, value) => {
        values.set(key, value);
      },
      removeItem: key => {
        values.delete(key);
      },
    });
    const drafts = reloaded.list<DiscussionDraft>('alice', 'project-a', 'discussion');
    expect(drafts).toHaveLength(2);
    expect(drafts.find(item => item.scope.statementVersionId === 'statement-a')?.value).toEqual(value);
    expect(JSON.stringify(drafts)).not.toContain('Bob private discussion');
    expect(JSON.stringify(drafts)).not.toContain('Another project');
    reloaded.removeIfUnchanged(submitted);
    expect(reloaded.list('alice', 'project-a', 'discussion')).toHaveLength(1);
    expect(reloaded.list('bob', 'project-a', 'discussion')).toHaveLength(1);
  });
  it('requires explicit review when a restored discussion uses a changed statement or source', () => {
    const draft: DiscussionDraft = {
      text: 'Preserved reasoning',
      visibility: 'members',
      baseline: { statementVersionId: 'v1', sourceDigest: 'source-1' },
    };
    expect(discussionDraftMatches(draft, { statementVersionId: 'v1', sourceDigest: 'source-1' })).toBe(true);
    expect(discussionDraftMatches(draft, { statementVersionId: 'v2', sourceDigest: 'source-1' })).toBe(false);
    expect(discussionDraftMatches(draft, { statementVersionId: 'v1', sourceDigest: 'source-2' })).toBe(false);
    expect(discussionDraftMatches(draft, {})).toBe(false);
    const reviewed = { ...draft, baseline: { statementVersionId: 'v2', sourceDigest: 'source-2' } };
    expect(discussionDraftMatches(reviewed, { statementVersionId: 'v2', sourceDigest: 'source-2' })).toBe(true);
    expect(reviewed.text).toBe(draft.text);
  });
  it('keeps a different local version when restoring account content and tracks the cloud base for later conflicts', () => {
    const { store } = fixture(),
      local = store.save(scope, { source: 'unsaved local reasoning' }, 'Local', 1);
    const recovered = store.restore({
      schema: 'theorem-os.human-draft.v1',
      scope,
      value: { source: 'phone account reasoning' },
      summary: 'Phone',
      updatedAt: '2026-11-10T00:00:00.000Z',
      accountRevision: 3,
    });
    const versions = store.list<{ source: string }>('alice', 'project-a', 'candidate');
    expect(versions).toHaveLength(2);
    expect(versions.map(item => item.value.source)).toContain('unsaved local reasoning');
    expect(recovered.accountRevision).toBe(3);
    expect(versions.find(item => item.scope.localRevision)?.accountRevision).toBe(1);
    const next = store.markAccountRevision(recovered, 4);
    expect(next?.accountRevision).toBe(4);
    expect(store.markAccountRevision(local, 5)).toBeUndefined();
    store.save(scope, { source: 'new edits during save' }, 'New', 4);
    expect(store.markAccountRevision(next!, 5)).toBeUndefined();
    expect(
      store
        .list<{ source: string }>('alice', 'project-a', 'candidate')
        .some(item => item.value.source === 'new edits during save'),
    ).toBe(true);
  });
  it('keeps private guidance, annotation threads and review purposes separate across tasks and accounts', () => {
    const { store } = fixture();
    const personal: ResearchDraftScope = {
      owner: 'alice',
      kind: 'guidance',
      runId: 'run-one',
      taskId: 'goal',
      taskVersion: 'v1',
    };
    store.save(personal, { text: 'Keep this direction' }, 'Guidance');
    store.save({ ...personal, taskVersion: 'v2' }, { text: 'Another version' }, 'Next');
    store.save({ ...personal, owner: 'bob' }, { text: 'Private Bob text' }, 'Bob');
    expect(store.list('alice', '', 'guidance')).toHaveLength(2);
    const reply = { ...personal, kind: 'annotation-reply' as const, threadId: 'thread-one' };
    store.save(reply, { text: 'The first reply' }, 'First');
    store.save({ ...reply, threadId: 'thread-two' }, { text: 'The second reply' }, 'Second');
    expect(store.list('alice', '', 'annotation-reply')).toHaveLength(2);
    const review = { ...scope, kind: 'review' as const, sourceFeedbackId: 'candidate-one' };
    store.save({ ...review, purpose: 'comment' }, { text: 'Review concern' }, 'Comment');
    store.save({ ...review, purpose: 'resubmit' }, { text: 'Author response' }, 'Response');
    expect(store.list('alice', 'project-a', 'review')).toHaveLength(2);
    expect(JSON.stringify(store.list('alice', '', 'guidance'))).not.toContain('Private Bob text');
  });
});
