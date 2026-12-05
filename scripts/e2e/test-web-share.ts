#!/usr/bin/env bun
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Page } from 'playwright';
import { readWebConfig } from '../../apps/web/config';
import { createWebService } from '../../apps/web/server';
import type { WebRunner } from '../../apps/web/runner';
import type { WebRun, WebRunInput } from '../../apps/web/shared';
import { shareSnapshot } from '../../apps/web/share';
import { selectHistoryRun } from './web-ui-controls';
import { audit } from './web-a11y';
import { freePort, postRun, readRun, settled, startBrowser, ready } from './web-scenario';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const output = path.join(root, 'out/web-ui-smoke');
await fs.access(path.join(root, 'out/web/share.js')).catch(() => {
  throw new Error('Run bun run build:web before the share check.');
});
await fs.mkdir(output, { recursive: true });
const port = await freePort(),
  origin = `http://127.0.0.1:${port}`;
const credential = 'sk-theoremos-share-fixture';
const proof = '/- proof 😀\n   /- nested sorry -/\n   note -/\n' + 'theorem fixture : True := by\n  trivial\n';
const runner: WebRunner = {
  async readiness() {
    return { ready: true, message: '本地分享验证环境' };
  },
  async run(input, send) {
    if (input.input.task === 'rejected') {
      send({ type: 'result', result: { status: 'evaluated_failed', proof, report: {} } });
      return;
    }
    send({
      type: 'result',
      result: {
        status: 'evaluated_passed',
        proof,
        report: {
          turns: 2,
          solveWallMs: 31_000,
          usage: { totalTokens: 48_000 },
          reason: 'PRIVATE-REASON',
          runId: 'PRIVATE-SOLVER-RUN',
          environment: { toolchain: 'leanprover/lean4:v4.36.0', mathlibRevision: 'f'.repeat(40) },
          candidateCheck: {
            passed: true,
            results: [{ theoremName: 'fixture', status: 'kernel_verified', stderrPreview: 'PRIVATE-DIAGNOSTIC' }],
          },
          evaluator: {
            status: 'passed',
            method: 'host-lean-kernel-all-targets',
            verification: {
              sourceDigest: 'e'.repeat(64),
              verification: { results: [{ theoremName: 'fixture', status: 'kernel_verified' }] },
            },
          },
        },
      },
    });
  },
};
const service = createWebService(
  readWebConfig({
    THEOREMOS_WEB_PORT: String(port),
    THEOREMOS_WEB_PUBLIC_URL: origin,
    THEOREMOS_WEB_STATIC_ROOT: path.join(root, 'out/web'),
  }),
  runner,
);
const input = (task: string): WebRunInput => ({
  providerId: 'openai',
  apiKey: credential,
  model: 'deepseek-flash',
  effort: 'max',
  environment: 'standard',
  source: 'theorem fixture : True := by\n  sorry\n',
  task,
  maxTurns: 4,
  maxRunSeconds: 120,
  workers: 1,
  coordination: 'independent',
});
const mark = (check: string) => console.log(`PASS ${check}`);
async function finished(page: Page, id: string) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const run = await readRun({ page }, id);
    if (run.status === 'completed') return run;
    await page.waitForTimeout(50);
  }
  throw new Error(`Run ${id} did not finish`);
}
async function open(page: Page, id: string) {
  await page.reload();
  await ready(page);
  await selectHistoryRun(page, id);
}
let browser: Awaited<ReturnType<typeof startBrowser>> | undefined;
try {
  browser = await startBrowser(service.server, port);
  const owner = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await owner.grantPermissions(['clipboard-read', 'clipboard-write'], { origin });
  const page = await owner.newPage();
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => {
    if (message.type() === 'error') errors.push(message.text());
  });
  await page.goto(origin);
  await ready(page);

  const rejected: WebRun = await postRun({ page }, input('rejected'));
  await finished(page, rejected.id);
  await open(page, rejected.id);
  assert.equal(await page.locator('[data-action="share-run"]').count(), 0, 'Only accepted runs offer a share link');
  const accepted: WebRun = await postRun({ page }, input('accepted'));
  const verified = await finished(page, accepted.id);
  await open(page, accepted.id);
  await page.locator('[data-action="share-run"]').click();
  await page.locator('#share-dialog[open]').waitFor();
  await page.locator('#create-share:enabled').waitFor();
  assert.match(await page.locator('#share-dialog').innerText(), /不会公开[\s\S]*API Key/u);
  await settled(page);
  assert.deepEqual(await audit(page, { scope: '#share-dialog' }), [], 'Share dialog accessibility');
  await page.screenshot({ path: path.join(output, 'share-dialog-1440.png') });
  await page.locator('#create-share').click();
  await page.locator('#share-link-row:not([hidden])').waitFor();
  const url = await page.locator('#share-url').inputValue();
  assert.match(url, new RegExp(`^${origin}/share\\.html#[A-Za-z0-9_-]{32}$`, 'u'));
  await page.locator('#copy-share').click();
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), url);
  mark('an accepted run creates a share link after listing what becomes public, and the link copies');

  // A visitor with no cookies sees the snapshot and never receives a session.
  const visitor = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await visitor.grantPermissions(['clipboard-read', 'clipboard-write'], { origin });
  const reader = await visitor.newPage();
  reader.on('pageerror', error => errors.push(error.stack ?? error.message));
  const wasm = reader.waitForResponse(response => new URL(response.url()).pathname === '/browser/workbench_bg.wasm');
  await reader.goto(url);
  assert.equal((await wasm).headers()['content-type'], 'application/wasm');
  await reader.locator('#share-content:not([hidden])').waitFor();
  const text = await reader.locator('body').innerText();
  assert.match(text, /Lean 陈述证明通过/u);
  assert.match(text, /Lean 内核 · 全部目标/u);
  assert.equal(await reader.locator('#share-code').textContent(), proof);
  assert.deepEqual(await reader.locator('#share-code .lean-comment').allTextContents(), [
    '/- proof 😀',
    '   /- nested sorry -/',
    '   note -/',
  ]);
  assert.equal(await reader.locator('#share-code .lean-placeholder').count(), 0);
  assert.equal(await reader.locator('#share-line-numbers').textContent(), '1\n2\n3\n4\n5');
  for (const secret of [credential, 'PRIVATE', accepted.id])
    assert.ok(!text.includes(secret), `Share page shows ${secret}`);
  assert.deepEqual(await visitor.cookies(), []);
  assert.equal(await reader.locator('meta[name="robots"]').getAttribute('content'), 'noindex, nofollow');
  await visitor.addCookies([{ name: 'share-cookie-fixture', value: 'disposable', url: origin }]);
  const publicRequest = reader.waitForRequest(request => new URL(request.url()).pathname.startsWith('/api/share/'));
  await reader.reload();
  assert.equal(await (await publicRequest).headerValue('cookie'), null);
  await visitor.clearCookies();
  await reader.locator('[data-share-jump="share-source-heading"]').click();
  assert.equal(
    await reader.locator('#share-source-heading').evaluate(heading => heading === document.activeElement),
    true,
  );
  await reader.locator('[data-share-view="source"]').click();
  assert.equal(await reader.locator('#share-code').textContent(), verified.source);
  await reader.locator('#share-copy').click();
  await reader.locator('#share-toast:visible').waitFor();
  assert.equal(await reader.evaluate(() => navigator.clipboard.readText()), verified.source);
  // Both downloads are named after the theorem, like the workbench's; the original problem says so.
  for (const [view, name, content] of [
    ['source', 'fixture-problem.lean', verified.source],
    ['proof', 'fixture.lean', proof],
  ] as const) {
    await reader.locator(`[data-share-view="${view}"]`).click();
    const [file] = await Promise.all([reader.waitForEvent('download'), reader.locator('#share-download').click()]);
    assert.equal(file.suggestedFilename(), name);
    assert.equal(await fs.readFile((await file.path())!, 'utf8'), content);
  }
  await reader.locator('[data-share-view="source"]').click();
  assert.deepEqual(await audit(reader), [], 'Share page accessibility');
  await reader.screenshot({ path: path.join(output, 'share-page-1440.png'), fullPage: true });
  for (const width of [375, 320]) {
    await reader.setViewportSize({ width, height: 760 });
    await settled(reader);
    assert.ok(
      await reader.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      `Share page overflows at ${width}px`,
    );
  }
  await reader.screenshot({ path: path.join(output, 'share-page-320.png'), fullPage: true });
  mark('a signed-out visitor reads the proof, source and checks without private fields, cookies or overflow');

  await page.locator('#stop-share').click();
  await page.locator('#create-share:not([hidden])').waitFor();
  await reader.reload();
  await reader.locator('#share-missing:not([hidden])').waitFor();
  await reader.goto(`${origin}/share.html#short`);
  await reader.locator('#share-missing-text', { hasText: '链接不完整' }).waitFor();
  mark('stopping the share ends the link at once, and a damaged link explains itself');

  // Public snapshots may have automatic, manual or legacy confirmation. Render each without upgrading its meaning.
  const original = '证明真命题 True 成立。 <img src=x onerror="window.shareInjected=true">';
  const token = 'N'.repeat(32);
  const snapshot = shareSnapshot({
    ...verified,
    formalization: {
      id: 'PRIVATE-FORMALIZATION',
      original,
      evidenceSha256: 'a'.repeat(64),
      confirmedAt: new Date().toISOString(),
      confirmation: 'automatic',
    },
  })!;
  snapshot.formalization!.review = {
    backtranslation: {
      mathematics: 'True holds.',
      assumptions: [],
      definitions: [],
      targets: [{ name: 'fixture', mathematics: 'True holds.' }],
    },
    correspondences: [
      {
        aspect: 'conclusions',
        relation: 'direct',
        original,
        originalStart: 0,
        originalEnd: original.length,
        leanText: 'True',
        lean: [{ line: 1, start: 18, end: 22 }],
        reviewers: 2,
        explanations: ['**Conclusion:** the code `True` agrees with $x=1$， as a fixture.'],
      },
    ],
  };
  await reader.route(`**/api/share/${token}`, route => route.fulfill({ json: { share: snapshot } }));
  await reader.setViewportSize({ width: 1440, height: 900 });
  for (const [confirmation, expected] of [
    ['automatic', /模型审核通过，未经人工确认/u],
    ['manual', /分享者已确认/u],
    [undefined, /未记录确认方式/u],
  ] as const) {
    snapshot.formalization!.confirmation = confirmation;
    await reader.goto(`${origin}/share.html?confirmation=${confirmation ?? 'legacy'}#${token}`);
    await reader.locator('#share-content:not([hidden])').waitFor();
    assert.equal(
      await reader.locator('#share-task').textContent(),
      original,
      'The original is public text, preserving every character',
    );
    assert.match(await reader.locator('#share-confirmation').innerText(), expected);
    assert.match(await reader.locator('#share-verdict').innerText(), /Lean 陈述证明通过/u);
    await reader.locator('#share-review > summary').click();
    assert.equal(await reader.locator('#share-backtranslation').innerText(), 'True holds.');
    assert.equal(await reader.locator('#share-correspondences blockquote').textContent(), original);
    assert.equal(await reader.locator('#share-task img, #share-correspondences img').count(), 0);
    assert.equal(await reader.evaluate(() => Boolean((window as any).shareInjected)), false);
    if (confirmation === 'automatic') {
      // The correspondence is rendered while its row is detached from the share document.
      const explanation = reader.locator('#share-correspondences article > p');
      assert.equal(await explanation.locator('strong').textContent(), 'Conclusion:');
      assert.equal(await explanation.locator('code').textContent(), 'True');
      const formula = explanation.locator('.math[data-math-state="ready"]');
      await formula.waitFor();
      assert.equal(await formula.getAttribute('title'), 'x=1');
      assert.match((await formula.locator('.katex-html > .katex-base').last().textContent()) ?? '', /，$/u);
      await reader.screenshot({ path: path.join(output, 'share-natural-1440.png'), fullPage: true });
    }
  }
  await reader.setViewportSize({ width: 320, height: 760 });
  assert.ok(await reader.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert.deepEqual(await audit(reader), []);
  await reader.screenshot({ path: path.join(output, 'share-natural-320.png'), fullPage: true });
  mark(
    'natural-language shares preserve original text and review, distinguish all confirmation states and render content safely at narrow widths',
  );
  await reader.getByRole('button', { name: 'English', exact: true }).click();
  await reader.getByRole('heading', { name: 'Read the proof', exact: true }).waitFor();
  assert.equal(new URL(reader.url()).hash, `#${token}`);
  assert.equal(new URL(reader.url()).searchParams.get('confirmation'), 'legacy');
  await reader.getByRole('button', { name: '中文', exact: true }).waitFor();
  assert.deepEqual(
    errors.filter(message => !/status of 404/u.test(message)),
    [],
  );
  console.log(
    'Share checks passed: eligibility, dialog, copy, signed-out view, private fields, narrow layout and revocation.',
  );
} finally {
  await browser?.close();
  await service.close();
}
