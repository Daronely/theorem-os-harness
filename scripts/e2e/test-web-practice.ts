#!/usr/bin/env bun
// A disposable static server: no account, API, model, Lean or production data is used.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import { chromium } from 'playwright';
import recordedPracticeEvidence from '../../docs/assets/replay.json';
import tutorial from '../../rust/cli/src/startup/tutorial.json';

const root = path.resolve(import.meta.dirname, '../..');
const assets = path.join(root, 'out/web');
const output = process.env.THEOREMOS_TEST_OUTPUT ?? path.join(root, 'out/product-continuity/practice');
const practiceStorageKey = 'theorem-os.research-practice.v1';
for (const artifact of ['practice.js', 'browser/workbench.js', 'browser/workbench_bg.wasm']) {
  await fs.access(path.join(assets, artifact)).catch(() => {
    throw new Error(`Missing ${artifact}. Run bun run build:web before testing the Rust exercise.`);
  });
}
await fs.mkdir(output, { recursive: true });
const mime: Record<string, string> = {
  '.html': 'text/html',
  '.css': 'text/css',
  '.js': 'text/javascript',
  '.svg': 'image/svg+xml',
  '.wasm': 'application/wasm',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.ttf': 'font/ttf',
};
const errors: string[] = [],
  unexpected: string[] = [],
  writes: string[] = [],
  results: unknown[] = [];
const server = http.createServer(async (request, response) => {
  try {
    const pathname = new URL(request.url!, 'http://localhost').pathname;
    const file = path.join(assets, pathname);
    const contents = await fs.readFile(file);
    response.writeHead(200, { 'Content-Type': mime[path.extname(file)] ?? 'application/octet-stream' });
    response.end(contents);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
const browser = await chromium.launch({ headless: true });
let failure: unknown;
try {
  for (const language of ['zh', 'en'])
    for (const width of [1440, 390, 320]) {
      const context = await browser.newContext({ viewport: { width, height: 1000 }, reducedMotion: 'reduce' });
      const page = await context.newPage(),
        label = `${language}-${width}`;
      page.on('pageerror', error => errors.push(`${label}: ${error.message}`));
      page.on('response', response => {
        if (response.status() >= 400) errors.push(`${response.status()} ${response.url()}`);
      });
      await page.route('**/*', route => {
        const request = route.request();
        if (request.method() !== 'GET') writes.push(`${request.method()} ${request.url()}`);
        if (new URL(request.url()).origin !== origin || new URL(request.url()).pathname.startsWith('/api/')) {
          unexpected.push(request.url());
          return route.abort();
        }
        return route.continue();
      });
      const checkWidth = async () =>
        assert.ok(
          await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
          `Overflow: ${label}`,
        );
      await page.goto(`${origin}/practice.html?lang=${language}`);
      await page.waitForSelector('[data-research-practice]');
      await page.waitForSelector('[data-math-state="ready"]');
      assert.equal(await page.locator('html').getAttribute('lang'), language === 'en' ? 'en' : 'zh-CN');
      assert.equal(
        await page.locator('[data-practice-language]').getAttribute('href'),
        `practice.html?lang=${language === 'en' ? 'zh' : 'en'}`,
      );
      assert.equal(await page.locator('[data-practice-node=evidence]').isDisabled(), true);
      await page.locator('[value=split][name=practice-route]').check();
      await page.locator('#practice-plan-note').fill('保留原题两个目标 / keep both goals');
      assert.equal(await page.locator('#practice-plan-note').evaluate(field => field === document.activeElement), true);
      assert.equal(await page.locator('[data-practice-approve]').isDisabled(), true);
      await page.locator('[data-practice-save-plan]').click();
      await page.waitForSelector('[data-practice-revision="2"]');
      await checkWidth();
      await page.evaluate(() => scrollTo(0, 0));
      await page.screenshot({ path: path.join(output, `${label}-plan.png`), fullPage: true });
      await page.locator('[data-practice-approve]').focus();
      await page.keyboard.press('Enter');
      await page.waitForSelector('[data-practice-panel=right]');
      assert.equal(await page.evaluate(() => document.activeElement?.id), 'practice-right-title');
      assert.equal(await page.locator('.practice-source code').textContent(), tutorial.replay.candidates[0]);
      await page.locator('[data-practice-next]').click();
      await page.locator('[value=drop-goal][name=practice-guidance]').check();
      const declinedNote = 'This should preserve the original problem. <keep both>';
      await page.locator('#practice-guidance-note').fill(declinedNote);
      assert.equal(
        await page.locator('#practice-guidance-note').evaluate(field => field === document.activeElement),
        true,
      );
      await page.locator('[data-practice-send-guidance]').click();
      await page.waitForSelector('[data-practice-guidance=declined]');
      assert.equal(await page.locator('[data-practice-guidance=declined] blockquote').textContent(), declinedNote);
      assert.equal(await page.locator('[data-practice-node=evidence]').isDisabled(), true);
      await page.locator('[value=use-lemma][name=practice-guidance]').check();
      await page.locator('#practice-guidance-note').fill('Use the standard-library lemma.');
      await page.locator('[data-practice-send-guidance]').click();
      await page.waitForSelector('[data-practice-guidance=accepted]');
      assert.equal(await page.locator('[data-practice-guidance=declined]').count(), 1);
      assert.equal(await page.locator('[data-practice-node=evidence]').isDisabled(), false);
      assert.equal(await page.locator('.practice-source code').textContent(), tutorial.replay.candidates[1]);
      assert.equal(await page.locator('[data-math-state="ready"]').count(), 2);
      await checkWidth();
      await page.evaluate(() => scrollTo(0, 0));
      await page.screenshot({ path: path.join(output, `${label}-guidance.png`), fullPage: true });
      await page.locator('[data-practice-open-evidence]').click();
      assert.equal(await page.evaluate(() => document.activeElement?.id), 'practice-evidence-title');
      for (const target of recordedPracticeEvidence.targets)
        assert.ok((await page.locator('.practice-receipts').innerText()).includes(target.receiptId));
      await page.locator('[data-practice-save-receipt]').click();
      await page.waitForSelector('[data-practice-saved]');
      const downloadWait = page.waitForEvent('download');
      await page.locator('[data-practice-download]').click();
      const download = await downloadWait,
        downloadFile = await download.path();
      const record = JSON.parse(await fs.readFile(downloadFile!, 'utf8'));
      assert.equal(record.mode, 'recorded-practice');
      assert.equal(record.modelInvoked, false);
      assert.equal(record.leanInvoked, false);
      assert.equal(record.exercise.revision, 2);
      assert.equal(record.exercise.guidance.length, 2);
      assert.deepEqual(record.originalRecording.evidence, recordedPracticeEvidence);
      assert.equal(record.originalRecording.proof, tutorial.replay.candidates[1]);
      await checkWidth();
      await page.evaluate(() => scrollTo(0, 0));
      await page.screenshot({ path: path.join(output, `${label}-evidence.png`), fullPage: true });
      await page.reload();
      await page.waitForSelector('[data-practice-panel=evidence] [data-practice-saved]');
      assert.deepEqual(
        JSON.parse(await page.evaluate(key => localStorage.getItem(key)!, practiceStorageKey)),
        record.exercise,
      );
      await page.locator('[data-practice-node=plan]').click();
      await page.locator('[value=direct][name=practice-route]').check();
      await page.locator('[data-practice-save-plan]').click();
      await page.waitForSelector('[data-practice-revision="3"]');
      assert.equal(await page.locator('[data-practice-node=right]').isDisabled(), true);
      assert.equal(await page.locator('[data-practice-node=evidence]').isDisabled(), true);
      const current = JSON.parse(await page.evaluate(key => localStorage.getItem(key)!, practiceStorageKey));
      assert.equal(current.approvedRevision, null);
      assert.equal(current.savedReceipt, undefined);
      assert.equal(current.guidance.length, 2);
      await page.locator('[data-practice-reset]').click();
      await page.waitForSelector('[data-practice-revision="1"]');
      assert.equal(await page.locator('[data-practice-node=right]').isDisabled(), true);
      results.push({
        language,
        width,
        planRevision: 2,
        guidance: ['declined', 'accepted'],
        receiptIds: recordedPracticeEvidence.targets.map(item => item.receiptId),
        reload: 'restored',
        editedPlan: 'requires new approval',
      });
      await context.close();
    }
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  await context.addInitScript(() => {
    Storage.prototype.setItem = () => {
      throw new Error('Storage unavailable in fixture');
    };
  });
  const page = await context.newPage();
  await page.goto(`${origin}/practice.html?lang=en`);
  await page.waitForSelector('.practice-history [role=alert]');
  await page.locator('[data-practice-approve]').click();
  await page.locator('[data-practice-next]').click();
  await page.locator('[data-practice-send-guidance]').click();
  await page.locator('[data-practice-open-evidence]').click();
  await page.locator('[data-practice-save-receipt]').click();
  assert.equal(await page.locator('[data-practice-saved]').count(), 1);
  results.push({ language: 'en', width: 390, storageUnavailable: 'exercise remains usable with an explicit notice' });
  await context.close();
  const restoreContext = await browser.newContext();
  const restorePage = await restoreContext.newPage();
  const seed = {
    schema: 1,
    plan: { route: 'split', note: 'Plan from the TypeScript exercise' },
    revision: 2,
    approvedRevision: 2,
    guidance: [
      {
        id: 1,
        revision: 2,
        instruction: 'use-lemma',
        note: 'Original guidance',
        at: '2026-11-10T12:00:00.000Z',
        accepted: true,
      },
    ],
    savedReceipt: { revision: 2, at: '2026-11-10T12:01:00.000Z' },
  };
  await restorePage.addInitScript(key => {
    const previous = sessionStorage.getItem('practice-restore-fixture');
    if (previous !== null) localStorage.setItem(key, previous);
  }, practiceStorageKey);
  await restorePage.goto(`${origin}/practice.html?lang=en`);
  for (const entry of [JSON.stringify(seed), JSON.stringify({ ...seed, revision: 3 }), '{broken']) {
    await restorePage.evaluate(value => sessionStorage.setItem('practice-restore-fixture', value), entry);
    await restorePage.reload();
    if (entry === JSON.stringify(seed)) {
      await restorePage.waitForSelector('[data-practice-panel=evidence] [data-practice-saved]');
      assert.deepEqual(
        JSON.parse(await restorePage.evaluate(key => localStorage.getItem(key)!, practiceStorageKey)),
        seed,
      );
    } else {
      await restorePage.waitForSelector('[data-practice-revision="1"] [data-practice-panel=plan]');
      assert.equal(await restorePage.locator('[data-practice-node=evidence]').isDisabled(), true);
    }
  }
  await restoreContext.close();
  results.push({ restore: 'loads prior exercise records and rejects inconsistent or malformed records' });
  assert.deepEqual(errors, []);
  assert.deepEqual(unexpected, []);
  assert.deepEqual(writes, []);
} catch (error) {
  failure = error;
  await browser
    .contexts()
    .at(-1)
    ?.pages()
    .at(-1)
    ?.screenshot({ path: path.join(output, 'failure.png'), fullPage: true })
    .catch(() => {});
} finally {
  await browser.close();
  await new Promise<void>(resolve => server.close(() => resolve()));
  await fs.writeFile(
    path.join(output, 'report.json'),
    JSON.stringify({ results, errors, unexpected, writes, ...(failure ? { failure: String(failure) } : {}) }, null, 2),
  );
}
if (failure) throw failure;
console.log(`Recorded research exercise passed ${results.length} scenarios. No API, model, Lean or write requests.`);
