import fs from 'node:fs/promises';
import { describe, expect, it } from 'vitest';
import {
  BackgroundReview,
  backgroundReviewPending,
  setBackgroundReviewRuntime,
  type BackgroundReviewRuntime,
  type BackgroundReviewState,
} from '../apps/web/client/backgroundReview';
import { translator } from '../apps/web/i18n';

const statuses: BackgroundReviewState['status'][] = [
  'queued',
  'running',
  'approved',
  'changes_requested',
  'unknown',
  'error',
  'cancelled',
  'interrupted',
];
const review = (
  status: BackgroundReviewState['status'],
  result?: BackgroundReviewState['result'],
): BackgroundReviewState => ({
  status,
  evidenceSha256: 'a'.repeat(64),
  sourceSha256: 'b'.repeat(64),
  queuedAt: '2026-11-09T04:00:00Z',
  ...(result ? { result } : {}),
});
const result: NonNullable<BackgroundReviewState['result']> = {
  schema: 'theorem-os.formalization-audit.v1',
  evidenceSha256: 'a'.repeat(64),
  sourceSha256: 'b'.repeat(64),
  snapshotDigest: 'c'.repeat(64),
  originalSha256: 'd'.repeat(64),
  environmentDigest: 'e'.repeat(64),
  model: 'test-model',
  effort: 'max',
  startedAt: '2026-11-09T04:00:01Z',
  finishedAt: '2026-11-09T04:00:02Z',
  session: {
    threadId: 'independent-review-fixture',
    turnId: 'review-turn',
    status: 'completed',
    inputDigest: 'f'.repeat(64),
    outputDigest: '0'.repeat(64),
    usage: {},
  },
  review: {
    verdict: 'changes_requested',
    summary: 'The statement omits the characteristic-zero assumption.',
    checks: {
      domains: true,
      assumptions: false,
      conclusions: true,
      definitions: true,
      quantifierScope: true,
      instanceCoherence: true,
    },
    issues: [
      {
        aspect: 'assumptions',
        originalFragment: 'Let K have characteristic 0.',
        leanFragment: 'variable (K : Type*) [Field K]',
        explanation: 'The Lean statement also permits fields of positive characteristic.',
      },
    ],
  },
};

const glue = new URL('../out/web/browser/workbench.js', import.meta.url);
const wasm = await fs.readFile(new URL('workbench_bg.wasm', glue)).catch(() => {
  throw new Error('Run bun run build:web before running background review tests.');
});
const runtime: BackgroundReviewRuntime & { initSync(options: { module: Uint8Array }): void } = await import(
  /* @vite-ignore */ glue.href
);
runtime.initSync({ module: wasm });
setBackgroundReviewRuntime(runtime);

const render = (value: BackgroundReviewState, compact = false, locale: 'zh' | 'en' = 'zh') =>
  runtime.render_background_review(value, compact, locale === 'en', translator(locale));

describe('background formalization review UI', () => {
  it('keeps polling only queued or running reviews', () => {
    expect(backgroundReviewPending()).toBe(false);
    expect(statuses.filter(status => backgroundReviewPending(review(status)))).toEqual(['queued', 'running']);
  });

  it('updates a compact running snapshot with a later request for changes', () => {
    const running = BackgroundReview({ review: review('running'), compact: true });
    const changed = BackgroundReview({ review: review('changes_requested', result), compact: true });
    expect(running?.props['data-background-review']).toBe('running');
    expect(running?.props.dangerouslySetInnerHTML.__html).toContain('代码已可使用，审核在后台同步进行。');
    expect(changed?.props['data-background-review']).toBe('changes_requested');
    const html = changed?.props.dangerouslySetInnerHTML.__html;
    expect(html).toContain('后台审核：需修改');
    expect(html).toContain(result.review.summary);
    expect(html).not.toContain('审核在后台同步进行');
    expect(html).not.toContain('<button');
  });

  it('shows the six checks, focusable fragments and source-language labels in the full review', () => {
    const text = render(review('changes_requested', result));
    expect(text).toContain('后台单次审核');
    expect(text).toContain('代码下载和证明可继续使用');
    expect(text).toContain('role="status" aria-live="polite" aria-atomic="true"');
    expect(text).toContain('data-source-language="en">英文原文');
    expect(text).toContain('translate="no" lang="en"');
    expect(text.match(/<li>/g)).toHaveLength(6);
    expect(text).toContain('<span>假设</span><span class="badge failed">未通过');
    expect(text.match(/class="badge passed">通过/g)).toHaveLength(5);
    expect(text).toContain(result.review.issues[0]!.originalFragment);
    expect(text).toContain(result.review.issues[0]!.leanFragment);
    expect(text).toContain(result.review.issues[0]!.explanation);
    expect(text).toContain('<pre tabindex="0" translate="no">');
    expect(text).not.toContain('回译');
  });

  it('localizes every status and omits absent reviews', () => {
    const labels = statuses.map(status => render(review(status), true, 'en').match(/<strong[^>]+>([^<]+)</)?.[1]);
    expect(new Set(labels).size).toBe(statuses.length);
    expect(labels.every(label => label?.startsWith('Background review'))).toBe(true);
    expect(BackgroundReview({})).toBeNull();
  });

  it('explains failures without displaying internal error codes', () => {
    for (const [reason, explanation] of [
      ['formalization_audit_session_incomplete', '后台审核未完成，已编译代码仍可使用。'],
      ['formalization_time_limit', '后台审核已达到设置的时间上限。'],
      ['formalization_token_limit', '后台审核已用完设置的 Token 预算。'],
      ['formalization_audit_queue_full', '后台审核队列已满，已编译代码仍可使用。'],
    ]) {
      const text = render({ ...review('error'), reason });
      expect(text).toContain(explanation);
      expect(text).not.toContain(reason);
    }
  });

  it('renders quoted mathematical evidence as text and marks a Chinese review in the English interface', () => {
    const evidence = structuredClone(result);
    evidence.review.summary = '形式化陈述没有保留原题中关于域的特征为零的假设。';
    evidence.review.issues[0] = {
      aspect: 'assumptions',
      originalFragment: 'Let K have characteristic <0>.',
      leanFragment: '(x < y) & z',
      explanation: '建议重新核对假设。',
    };
    const text = render(review('changes_requested', evidence), false, 'en');
    expect(text).toContain('data-source-language="zh">In Chinese');
    expect(text).toContain('translate="no" lang="zh"');
    expect(text).toContain('Let K have characteristic &lt;0&gt;.');
    expect(text).toContain('(x &lt; y) &amp; z');
  });
});
