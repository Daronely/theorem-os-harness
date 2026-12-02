#!/usr/bin/env bun
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium, type BrowserContext, type Page, type Route } from 'playwright';
import { readWebConfig } from '../../apps/web/config';
import { createWebService } from '../../apps/web/server';
import type { WebRunner } from '../../apps/web/runner';
import type { WebResult, WebRun, WebRunInput } from '../../apps/web/shared';
import {
  closeDialog,
  historyDocked,
  openHistory,
  openRunMenu,
  refresh,
  refreshHistory,
  runMenu,
  showArtifacts as showRunArtifacts,
} from './web-ui-controls';
import {
  deferred,
  freePort,
  postRun,
  ready,
  type RequestRecord,
  type ScenarioSuite,
  startBrowser,
  webScenario,
  writeScenarioReport,
  runtimeWrite,
} from './web-scenario';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const output = path.join(root, 'out/web-ui-smoke');
const reportFile = path.join(output, 'results-report.json');
await fs.access(path.join(root, 'out/web/app.js')).catch(() => {
  throw new Error('Run bun run build:web before the results check.');
});
await fs.mkdir(output, { recursive: true });
await fs.rm(reportFile, { force: true });
const port = await freePort();
const origin = `http://127.0.0.1:${port}`;
const credential = `sk-theoremos-results-fixture-${crypto.randomUUID()}`;
const source = 'theorem result_fixture : True := by trivial\n';
const markup = '<img data-report-injection src=x onerror="window.__reportInjected=true">';
const theoremName = `Fixture.report_${'long_identifier_'.repeat(8)}${markup}`;
const diagnostic = `Submission.lean:2:3: error: candidate does not prove the original theorem\n${markup}\n<&> \"quoted\"`;
const failedReport: Record<string, unknown> = {
  schema: 'deepscientist.math.run.v2',
  runId: 'internal-solver-run-fixture',
  problemId: 'fixture-problem',
  status: 'evaluated_failed',
  solver_ready_receipt_valid: true,
  completion_signal_valid: false,
  turns: 2,
  solveWallMs: 12_750,
  usage: { totalTokens: 1200, inputTokens: 900, outputTokens: 300 },
  candidateCheck: {
    passed: true,
    status: 'kernel_verified',
    results: [{ theoremName, status: 'kernel_verified', sorryCount: 0, admitCount: 0 }],
  },
  evaluator: {
    status: 'failed',
    method: 'host-lean-kernel-all-targets',
    official: false,
    verification: {
      passed: false,
      commit: 'b'.repeat(40),
      sourceDigest: 'a'.repeat(64),
      verification: {
        schema: 'deepscientist.mathematics.verification-batch/v1',
        status: 'failed',
        durationMs: 1234,
        results: [
          {
            theoremName,
            proofPath: 'Submission.lean',
            status: 'failed',
            sorryCount: 1,
            admitCount: 0,
            goalsRemaining: 1,
            error: diagnostic,
            stdoutPreview: 'Fixture Lean stdout',
            stderrPreview: 'Fixture Lean stderr',
          },
        ],
        events: [],
      },
    },
  },
  customPayload: { untouched: true, markup, values: [0, false, null, { nested: 'preserve this field' }] },
};
const result = (report: Record<string, unknown> = {}, status = 'incomplete'): WebResult => ({
  status,
  proof: source,
  report,
});
type Control = { emit(value: WebResult): void; finish(value?: WebResult): void; fail(error: Error): void };
const controls = new Map<string, Control>();
let workerStarts = 0;
const runner: WebRunner = {
  async readiness() {
    return { ready: true, message: 'Local results fixture' };
  },
  async run(input, send, signal) {
    workerStarts++;
    await new Promise<void>((resolve, reject) => {
      const cleanup = () => {
        signal.removeEventListener('abort', abort);
        controls.delete(input.id);
      };
      const abort = () => {
        cleanup();
        reject(new Error('Cancelled fixture'));
      };
      signal.addEventListener('abort', abort, { once: true });
      controls.set(input.id, {
        emit: value => send({ type: 'result', result: value }),
        finish: value => {
          if (value) send({ type: 'result', result: value });
          cleanup();
          resolve();
        },
        fail: error => {
          cleanup();
          reject(error);
        },
      });
      if (signal.aborted) abort();
    });
  },
};
const service = createWebService(
  readWebConfig({
    THEOREMOS_WEB_PORT: String(port),
    THEOREMOS_WEB_PUBLIC_URL: origin,
    THEOREMOS_WEB_STATIC_ROOT: path.join(root, 'out/web'),
    THEOREMOS_WEB_CONCURRENCY: '8',
    THEOREMOS_WEB_QUEUE_LIMIT: '32',
  }),
  runner,
);
type Harness = {
  page: Page;
  context: BrowserContext;
  requests: RequestRecord[];
  runIds: string[];
  releases: Array<() => void>;
  intercept?: (route: Route) => Promise<boolean>;
};
const checks: Array<{ name: string; elapsedMs: number; requests: RequestRecord[] }> = [];
const screenshots: string[] = [];
const archiveDownloads: Array<{ status: 'cancelled' | 'error'; from: 'header' | 'confirmation' }> = [];
const widths = [1440, 375, 320];
let browser: Awaited<ReturnType<typeof chromium.launch>> | undefined;
const suite: ScenarioSuite = { origin, output, checks, failedScenario: '' };
const pathname = (route: Route) => new URL(route.request().url()).pathname;
const isList = (route: Route) => route.request().method() === 'GET' && pathname(route) === '/api/runs';
const isDelete = (route: Route, id?: string) =>
  route.request().method() === 'DELETE' && (!id || pathname(route) === `/api/runs/${id}`);
const deleteCount = (h: Harness, id?: string) =>
  h.requests.filter(request => request.method === 'DELETE' && (!id || request.pathname === `/api/runs/${id}`)).length;
const scenario = (name: string, run: (h: Harness) => Promise<void>) =>
  webScenario<Harness>(browser!, suite, name, run, {
    context: { viewport: { width: 1440, height: 900 }, permissions: ['clipboard-read', 'clipboard-write'] },
    harness: (page, context) => ({ page, context, requests: [], runIds: [], releases: [] }),
    routes: 'api',
    open: async ({ page }) => {
      await page.goto(origin);
      await ready(page);
    },
    timeout: { label: 'Results', seconds: 0 },
    failure: { prefix: 'results-', fullPage: true },
    cleanup: h => {
      for (const release of h.releases) release();
      for (const id of h.runIds) controls.get(id)?.finish(result());
    },
  });
async function createRun(h: Harness, title: string, completed: WebResult | null = result()): Promise<WebRun> {
  const input: WebRunInput = {
    providerId: 'openai',
    apiKey: credential,
    model: 'fixture-results-model',
    effort: 'low',
    environment: 'standard',
    source,
    task: title,
    maxTurns: 2,
    maxRunSeconds: 60,
    workers: 1,
    coordination: 'independent',
  };
  const run = await postRun(h, input);
  h.runIds.push(run.id);
  assert.ok(controls.has(run.id), 'fixture worker must have started');
  if (completed) controls.get(run.id)!.finish(completed);
  return h.page.evaluate(async id => (await (await fetch(`/api/runs/${id}`)).json()).run as WebRun, run.id);
}
async function select(h: Harness, id: string) {
  await openHistory(h.page);
  const entry = h.page.locator(`#run-list [data-run-id="${id}"]`);
  if (historyDocked(h.page)) await entry.click();
  else await closeDialog(h.page, '#history-dialog', () => entry.click());
  await h.page.locator(`#run-list [data-run-id="${id}"][aria-pressed="true"]`).waitFor({ state: 'attached' });
  await showArtifacts(h.page);
  await h.page.locator('#detail-tab-result').click();
}
async function openResultActions(page: Page) {
  const more = page.locator('[data-chat-result-more]');
  if ((await more.count()) && !(await more.evaluate(element => (element as HTMLDetailsElement).open)))
    await more.locator(':scope > summary').click();
}
async function showArtifacts(page: Page) {
  // Accepted runs keep their trajectory/report actions inside the native More disclosure.
  await openResultActions(page);
  await showRunArtifacts(page);
}
async function showDelete(h: Harness, id: string) {
  await select(h, id);
  await runMenu(h.page, 'delete-run');
  await h.page.locator('#delete-run-dialog[open]').waitFor();
}
async function deleteSelected(h: Harness, id: string) {
  await showDelete(h, id);
  await h.page.locator('#confirm-delete').click();
  await h.page.locator(`#run-list [data-run-id="${id}"]`).waitFor({ state: 'detached' });
  await h.page.locator('#delete-run-dialog[open]').waitFor({ state: 'hidden' });
}
async function screenshot(page: Page, name: string) {
  await page.waitForFunction(() => !document.querySelector('[data-motion]'));
  await page.screenshot({ path: path.join(output, name), fullPage: true });
  screenshots.push(name);
}
async function assertNoResultArchive(h: Harness, run: WebRun, status: 'cancelled' | 'error') {
  async function downloadArchive(selector: string, from: 'header' | 'confirmation') {
    if (from === 'header') await openRunMenu(h.page);
    const link = h.page.locator(selector);
    await link.waitFor({ state: 'visible' });
    const pending = h.page.waitForEvent('download');
    await link.click();
    const downloaded = await pending;
    assert.equal(downloaded.suggestedFilename(), `theoremos-${run.id}.json`);
    const raw = await fs.readFile((await downloaded.path())!, 'utf8');
    const archive = JSON.parse(raw) as { schema: string; run: WebRun };
    assert.equal(archive.schema, 'theorem-os.web-archive.v2');
    assert.equal(archive.run.id, run.id);
    assert.equal(archive.run.status, status);
    assert.equal(archive.run.result, undefined);
    assert.equal(archive.run.source, run.source);
    assert.equal(archive.run.task, run.task);
    assert.ok(archive.run.events.length > 0);
    assert.equal(raw.includes(credential), false);
    archiveDownloads.push({ status, from });
  }
  await downloadArchive(`#run-detail a[download][href="/api/runs/${run.id}/download"]`, 'header');
  const before = deleteCount(h);
  await showDelete(h, run.id);
  await screenshot(h.page, `results-${status}-archive-confirmation.png`);
  await downloadArchive('#delete-download', 'confirmation');
  await h.page.locator('#cancel-delete').click();
  await h.page.locator('#delete-run-dialog[open]').waitFor({ state: 'hidden' });
  assert.equal(deleteCount(h), before);
}
async function assertNoInjection(page: Page) {
  assert.equal(await page.locator('[data-report-injection]').count(), 0, 'report markup must be escaped');
  assert.equal(await page.evaluate(() => (window as unknown as Record<string, unknown>).__reportInjected), undefined);
}
async function assertHorizontalFit(page: Page, selector: string, width: number) {
  assert.equal(
    await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
    true,
    `document overflow at ${width}`,
  );
  const bounds = await page.locator(selector).boundingBox();
  assert.ok(
    bounds && bounds.x >= 0 && bounds.x + bounds.width <= width + 1,
    `${selector} overflows ${width}px viewport`,
  );
}
const writeReport = (status: 'passed' | 'failed', error?: unknown) =>
  writeScenarioReport(
    reportFile,
    suite,
    status,
    error,
    'Real HTTP service and Chromium with controlled worker results and response failures. No Docker, Lean or model provider is called.',
    { workerStarts, checks, widths, screenshots, archiveDownloads },
  );
try {
  browser = await startBrowser(service.server, port);

  await scenario(
    'Library installation and accepted proof references stay distinct and fit every result viewport',
    async h => {
      const declaration = `TheoremOS.${'long_library_namespace_'.repeat(7)}.exchange`;
      const libraryUsage = {
        schema: 'theorem-os.web-library-usage.v1',
        library: { id: 'example/proof-library', revision: 'v1', catalogDigest: 'c'.repeat(64) },
        installedModules: 3,
        installationRounds: 1,
        proof: {
          scope: 'independently-accepted-original-proofs',
          coverage: 'available',
          targetCount: 1,
          coveredTargets: 1,
          referenceCount: 1,
          references: [
            { name: declaration, file: 'Submission/Library/NativeLib/Exchange.lean', sourceDigest: 'd'.repeat(64) },
          ],
          omittedReferences: 0,
        },
      };
      const report = { libraryUsage, evaluator: { status: 'passed', method: 'host-lean-kernel-all-targets' } };
      const run = await createRun(h, 'Accepted library proof', result(report, 'evaluated_passed'));
      await refresh(h);
      await select(h, run.id);
      await showArtifacts(h.page);
      // Library provenance is reproduction detail; it sits in the report's folded run data.
      await h.page.locator('[data-report-more] > summary').click();
      const section = h.page.locator('[data-report-library]');
      await section.waitFor();
      assert.deepEqual(await section.locator('.report-metrics dd').allTextContents(), ['3', '1', '1']);
      await section.locator('summary').filter({ hasText: '查看引用的公开声明' }).click();
      await section.locator('summary').filter({ hasText: '库版本凭据' }).click();
      for (const width of widths) {
        await h.page.setViewportSize({ width, height: width > 850 ? 900 : 812 });
        assert.ok((await section.innerText()).includes(declaration));
        await assertHorizontalFit(h.page, '[data-report-library]', width);
      }
      await h.page.setViewportSize({ width: 1440, height: 900 });
      await h.page.locator('[data-report-view="json"]').click();
      assert.deepEqual(JSON.parse((await h.page.locator('.code-scroll.report code').textContent())!), report);

      const pending = await createRun(
        h,
        'Installed library without accepted proof',
        result({
          libraryUsage: {
            ...libraryUsage,
            proof: {
              ...libraryUsage.proof,
              coverage: 'unknown',
              coveredTargets: 0,
              referenceCount: null,
              references: [],
            },
          },
        }),
      );
      await refresh(h);
      await select(h, pending.id);
      await showArtifacts(h.page);
      await h.page.locator('[data-report-more] > summary').click();
      const unverified = h.page.locator('[data-report-library]');
      await unverified.waitFor();
      assert.deepEqual(await unverified.locator('.report-metrics dd').allTextContents(), ['3', '1', '未记录']);
      assert.ok((await unverified.innerText()).includes('尚无独立验收的库引用记录。'));
      assert.equal(await unverified.locator('li').count(), 0);
      assert.equal(
        h.requests.filter(request => request.method === 'POST' && request.pathname === '/api/runs').length,
        2,
      );
    },
  );

  await scenario(
    'Accepted-result More actions open reports, verification downloads and sharing while unsupported explanation stays unavailable',
    async h => {
      const run = await createRun(
        h,
        'Accepted conversation actions',
        result(
          {
            candidateCheck: { passed: true, results: [{ theoremName: 'result_fixture', status: 'kernel_verified' }] },
            evaluator: { status: 'passed', method: 'host-lean-kernel-all-targets' },
          },
          'evaluated_passed',
        ),
      );
      await refresh(h);
      await select(h, run.id);
      await h.page.locator('#close-research-output').click();
      const report = h.page.locator('[data-research-artifact="result"]');
      const more = h.page.locator('[data-chat-result-more]');
      const writes = h.requests.filter(runtimeWrite).length;
      for (const width of widths) {
        await h.page.setViewportSize({ width, height: width > 850 ? 900 : 812 });
        if (await more.evaluate(element => (element as HTMLDetailsElement).open))
          await more.locator(':scope > summary').click();
        assert.equal(await report.isVisible(), false, 'accepted-result reports start behind More');
        await more.locator(':scope > summary').click();
        await report.waitFor({ state: 'visible' });
        assert.equal((await report.innerText()).trim(), '查看验收报告');
        await assertHorizontalFit(h.page, '[data-chat-result-more]', width);
        await report.scrollIntoViewIfNeeded();
        await screenshot(h.page, `results-${width}-accepted-more.png`);
        await report.click();
        await h.page.locator('#detail-panel[data-tab="result"] .result-verdict.passed').waitFor();
        assert.equal(await h.page.locator('#detail-tab-result').getAttribute('aria-selected'), 'true');
        await h.page.locator('#close-research-output').click();
        await report.waitFor();
      }
      await h.page.setViewportSize({ width: 1440, height: 900 });
      await h.page.locator('[data-chat-answer][data-chat-answer-status="unavailable"]').waitFor();
      assert.equal(
        await h.page.locator('[data-chat-answer-unavailable]').innerText(),
        '证明讲解目前只支持 Sub2API 模型服务。',
      );
      assert.equal(
        await h.page.locator('[data-chat-explain]').count(),
        0,
        'the OpenAI fixture must not offer unsupported explanation generation',
      );
      const download = h.page.waitForEvent('download');
      await h.page.locator('[data-chat-download-kit]').click();
      const kit = await download;
      assert.equal(kit.suggestedFilename(), `theoremos-${run.id.slice(0, 8)}-verify.zip`);
      const archive = await fs.readFile((await kit.path())!);
      assert.ok(archive.includes(Buffer.from('Original.lean')) && archive.includes(Buffer.from('Submission.lean')));
      assert.equal(archive.includes(Buffer.from(credential)), false);
      await h.page.locator('[data-chat-share]').click();
      await h.page.locator('#share-dialog[open]').waitFor();
      await h.page.locator('#create-share:enabled').waitFor();
      assert.equal(await h.page.locator('#share-run-title').textContent(), run.title);
      await screenshot(h.page, 'results-accepted-share-dialog.png');
      await closeDialog(h.page, '#share-dialog', () => h.page.locator('#close-share').click());
      assert.equal(
        h.requests.filter(runtimeWrite).length,
        writes,
        'opening result actions must not start research or create a share',
      );
    },
  );

  await scenario(
    'The conversation opens a failed run report and recovers its original settings with a higher time budget',
    async h => {
      const run = await createRun(
        h,
        'Conversation budget recovery',
        result({ stopReason: 'math_run_stopped' }, 'limit_reached'),
      );
      await refresh(h);
      await select(h, run.id);
      await h.page.locator('#close-research-output').click();
      const report = h.page.locator('[data-research-artifact="result"]');
      await report.waitFor();
      assert.equal((await report.innerText()).trim(), '查看原因与报告');
      assert.equal(
        await h.page.locator('[data-chat-explain], [data-chat-download-kit], [data-chat-share]').count(),
        0,
        'a stopped run must not offer accepted-proof actions',
      );
      const writes = h.requests.filter(runtimeWrite).length;
      await report.click();
      await h.page
        .locator('#detail-panel[data-tab="result"] .result-verdict')
        .filter({ hasText: '已达到解题时间预算' })
        .waitFor();
      await h.page.locator('#close-research-output').click();
      await h.page.locator('[data-chat-recovery="budget"]').click();
      await h.page.locator('#run-settings[open]').waitFor();
      assert.equal(await h.page.locator('body').getAttribute('data-view'), 'draft');
      assert.equal(await h.page.evaluate(() => document.activeElement?.id), 'max-seconds');
      assert.equal(await h.page.locator('#max-seconds').inputValue(), String(run.maxRunSeconds * 2));
      for (const [id, value] of Object.entries({
        source: run.source,
        task: run.task,
        provider: run.providerId,
        model: run.model,
        environment: run.environment,
        effort: run.effort,
        'max-turns': run.maxTurns,
        workers: run.workers,
      }))
        assert.equal(await h.page.locator(`#${id}`).inputValue(), String(value), `budget recovery changed ${id}`);
      assert.equal(await h.page.locator('#api-key').inputValue(), '');
      assert.equal(
        h.requests.filter(runtimeWrite).length,
        writes,
        'recovery prepares a draft without submitting another run',
      );
    },
  );

  await scenario(
    'Candidate acceptance stays separate from failed independent evaluation; diagnostics and JSON remain intact',
    async h => {
      const run = await createRun(h, 'Failed independent evaluation', result(failedReport, 'evaluated_failed'));
      await refresh(h);
      await select(h, run.id);
      await h.page.locator('.report-summary').waitFor();
      assert.equal(await h.page.locator('[data-report-view="summary"]').getAttribute('aria-pressed'), 'true');
      assert.equal(
        await h.page.locator('[data-check-stage="candidate"] .report-check-heading .badge.passed').count(),
        1,
      );
      assert.equal(
        await h.page.locator('[data-check-stage="evaluation"] .report-check-heading .badge.failed').count(),
        1,
      );
      assert.equal(await h.page.locator('#detail-panel .result-verdict.passed').count(), 0);
      assert.equal(await h.page.locator('#detail-panel .result-verdict.failed').count(), 1);
      // The candidate was checked and failed: its card says so rather than 尚未验收, which reads as never checked.
      assert.equal(
        (await h.page.locator('#detail-panel .result-proof h3 .badge.failed').innerText()).trim(),
        '验收未通过',
      );
      assert.equal(await h.page.locator('#detail-panel .result-proof h3 .badge.warning').count(), 0);
      const target = h.page.locator('[data-check-stage="evaluation"] .verification-target').first();
      assert.ok((await target.innerText()).includes(theoremName));
      assert.equal(await target.locator('.target-diagnostics[open]').count(), 1);
      assert.ok((await target.locator('.target-diagnostics').innerText()).includes(diagnostic));
      await assertNoInjection(h.page);
      await screenshot(h.page, 'results-desktop-1440-summary.png');
      // The copied file is the rejected candidate, and the toast says so rather than calling it a proof.
      await h.page.locator('#detail-panel .result-proof [data-action="copy-proof"]').click();
      assert.equal(await h.page.evaluate(() => navigator.clipboard.readText()), source);
      await h.page.locator('#toast').filter({ hasText: '候选源码已复制' }).waitFor();
      await h.page.locator('[data-report-view="json"]').click();
      assert.equal(
        await h.page.locator('.code-scroll.report code').textContent(),
        JSON.stringify(failedReport, null, 2),
      );
      await h.page.locator('[data-action="copy-report"]').click();
      assert.deepEqual(JSON.parse(await h.page.evaluate(() => navigator.clipboard.readText())), failedReport);
      const download = h.page.waitForEvent('download');
      await h.page.locator('[data-action="download-report"]').click();
      assert.deepEqual(JSON.parse(await fs.readFile((await (await download).path())!, 'utf8')), failedReport);
      await h.page.locator('[data-report-view="summary"]').click();
      await h.page.locator('.report-summary').waitFor();
      await assertNoInjection(h.page);
    },
  );

  await scenario(
    'Long diagnostics disclose clipping and open the intact original report at desktop and mobile widths',
    async h => {
      const prefix = `${diagnostic}\n${'Lean diagnostic context '.repeat(200)}`.slice(0, 4000);
      assert.equal(prefix.length, 4000);
      const report = {
        candidateCheck: {
          passed: false,
          results: [
            {
              theoremName: 'Fixture.long_diagnostic',
              status: 'failed',
              error: `${prefix}first-tail`,
              stdoutPreview: `${prefix}different-tail`,
              stderrPreview: 'Short stderr remains visible',
            },
          ],
        },
      };
      const run = await createRun(h, 'Clipped report fixture', result(report, 'evaluated_failed'));
      await refresh(h);
      await select(h, run.id);
      for (const width of widths) {
        await h.page.setViewportSize({ width, height: width > 850 ? 900 : 812 });
        await showArtifacts(h.page);
        await h.page.locator('[data-report-view="summary"]').click();
        assert.equal(
          await h.page.locator('.diagnostic-entry').count(),
          3,
          'diagnostics with different tails must remain separate',
        );
        assert.equal(await h.page.locator('.diagnostic-limit').count(), 2, 'only clipped diagnostics show the notice');
        assert.deepEqual(await h.page.locator('.diagnostic-output').allTextContents(), [
          prefix,
          prefix,
          'Short stderr remains visible',
        ]);
        await assertHorizontalFit(h.page, '.diagnostic-entry:first-of-type .diagnostic-limit', width);
        await assertNoInjection(h.page);
        const link = h.page.locator('.report-detail-link').last();
        await link.scrollIntoViewIfNeeded();
        assert.ok(
          (await h.page.locator('#detail-panel').evaluate(panel => panel.scrollTop)) > 0,
          'the original-report entry must be tested from a scrolled diagnostic',
        );
        await screenshot(h.page, `results-${width}-clipped-diagnostic.png`);
        await assertHorizontalFit(h.page, '.diagnostic-entry:first-of-type .report-detail-link', width);
        const before = h.requests.filter(runtimeWrite).length;
        await link.click();
        assert.equal(await h.page.locator('[data-report-view="json"]').getAttribute('aria-pressed'), 'true');
        assert.deepEqual(JSON.parse((await h.page.locator('.code-scroll.report code').textContent())!), report);
        assert.equal(
          await h.page.locator('[data-report-view="json"]').evaluate(button => button === document.activeElement),
          true,
          'opening the original report must leave focus on the JSON view control',
        );
        assert.ok(
          await h.page.locator('#detail-panel').evaluate(panel => {
            const report =
              panel.querySelector('.result-report')!.getBoundingClientRect().top - panel.getBoundingClientRect().top;
            return (
              Math.abs(report) <= 2 || (report > 0 && panel.scrollTop + panel.clientHeight >= panel.scrollHeight - 1)
            );
          }),
          'switching reports must return the result tab to the beginning of the report',
        );
        assert.equal(await h.page.locator('.code-scroll.report').evaluate(report => report.scrollTop), 0);
        const jsonButton = await h.page.locator('[data-report-view="json"]').boundingBox();
        assert.ok(
          jsonButton && jsonButton.y >= 0 && jsonButton.y + jsonButton.height <= h.page.viewportSize()!.height,
          'the focused JSON view control must be visible',
        );
        await screenshot(h.page, `results-${width}-original-report.png`);
        assert.equal(h.requests.filter(runtimeWrite).length, before, 'opening the report must not write to the API');
        await h.page.locator('[data-action="copy-report"]').click();
        assert.deepEqual(JSON.parse(await h.page.evaluate(() => navigator.clipboard.readText())), report);
      }
      const download = h.page.waitForEvent('download');
      await h.page.locator('[data-action="download-report"]').click();
      assert.deepEqual(JSON.parse(await fs.readFile((await (await download).path())!, 'utf8')), report);
    },
  );

  await scenario(
    'Missing and malformed reports remain readable; canceled and error records without results retain downloadable archives',
    async h => {
      const reports = [
        {},
        {
          status: 'evaluated_passed',
          candidateCheck: {
            passed: 'true',
            status: { invalid: true },
            results: [null, 5, {}, { theoremName: markup, status: ['kernel_verified'] }],
          },
          evaluator: { status: ['passed'], verification: { verification: { results: 'not-an-array' } } },
          turns: -1,
          solveWallMs: '1000',
          usage: { totalTokens: '999', inputTokens: -2 },
          custom: markup,
        },
      ];
      for (const [index, report] of reports.entries()) {
        const run = await createRun(h, `Compatibility report ${index}`, result(report));
        await refresh(h);
        await select(h, run.id);
        await h.page.locator('.report-summary').waitFor();
        assert.equal(await h.page.locator('#detail-panel .result-verdict.passed').count(), 0);
        assert.equal(await h.page.locator('.report-check-heading .badge.passed').count(), 0);
        await assertNoInjection(h.page);
        await h.page.locator('[data-report-view="json"]').click();
        assert.deepEqual(JSON.parse((await h.page.locator('.code-scroll.report code').textContent())!), report);
      }
      const broken = await createRun(h, 'Error without a result', null);
      controls.get(broken.id)!.fail(new Error(`Fixture worker error ${markup}`));
      await refresh(h);
      await select(h, broken.id);
      // The verdict explains the failure; the worker's text stays folded until asked for.
      assert.equal(await h.page.locator('.result-diagnostics details').getAttribute('open'), null);
      await h.page.locator('.result-diagnostics summary').click();
      await h.page.locator('.diagnostic-output').waitFor();
      assert.ok((await h.page.locator('#detail-panel').innerText()).includes('Fixture worker error'));
      await assertNoInjection(h.page);
      await assertNoResultArchive(h, broken, 'error');
      const cancelled = await createRun(h, 'Cancelled without a result', null);
      await refresh(h);
      await select(h, cancelled.id);
      await h.page.locator('[data-action="cancel"]').click();
      await h.page.locator('#confirm-cancel-run').click();
      await h.page.locator('#detail-panel .result-verdict').filter({ hasText: '运行已取消' }).waitFor();
      await assertNoResultArchive(h, cancelled, 'cancelled');
    },
  );

  await scenario('An early passed result cannot make a still-running task accepted or deletable', async h => {
    const run = await createRun(h, 'Running worker with an early result', null);
    const early = result({ candidateCheck: { passed: true }, evaluator: { status: 'passed' } }, 'evaluated_passed');
    controls.get(run.id)!.emit(early);
    await refresh(h);
    await select(h, run.id);
    await h.page.locator('.report-summary').waitFor();
    assert.equal(await h.page.locator('.run-row.selected .badge.passed').count(), 0);
    assert.equal(await h.page.locator('#detail-panel .result-verdict.passed').count(), 0);
    assert.equal(await h.page.locator('[data-action="delete-run"]').count(), 0);
    await h.page.locator('#detail-tab-source').click();
    assert.equal(await h.page.locator('[data-source-view="proof"]').innerText(), '候选源码');
    controls.get(run.id)!.finish();
    await refresh(h);
    await h.page.locator('.run-row.selected .badge.passed').waitFor({ state: 'attached' });
    await h.page.locator('[data-action="delete-run"]').waitFor({ state: 'attached' });
  });

  await scenario('Cancel, close and Escape dismiss deletion without issuing DELETE', async h => {
    const title = `Delete confirmation ${markup}`;
    const run = await createRun(h, title);
    await refresh(h);
    for (const action of ['cancel', 'close', 'escape']) {
      await showDelete(h, run.id);
      assert.equal(await h.page.locator('#delete-title').textContent(), run.title);
      if (await h.page.locator('#delete-download').isVisible())
        assert.ok((await h.page.locator('#delete-download').getAttribute('href'))?.includes(run.id));
      await assertNoInjection(h.page);
      if (action === 'escape') await h.page.keyboard.press('Escape');
      else await h.page.locator(action === 'cancel' ? '#cancel-delete' : '#close-delete').click();
      await h.page.locator('#delete-run-dialog[open]').waitFor({ state: 'hidden' });
      // The kept run's menu, where the dialog was opened, gets the keyboard back.
      await h.page
        .waitForFunction(() => document.activeElement?.matches('[data-run-menu]>summary'), undefined, { timeout: 0 })
        .catch(() => assert.fail(`focus returns to the run menu after ${action}`));
    }
    assert.equal(deleteCount(h), 0);
    assert.equal(await h.page.locator(`#run-list [data-run-id="${run.id}"]`).count(), 1);
  });

  await scenario(
    'Successful deletion sends one request, selects an adjacent run, and handles the final empty list',
    async h => {
      const first = await createRun(h, 'First run');
      const middle = await createRun(h, 'Middle run');
      const last = await createRun(h, 'Last run');
      await refresh(h);
      await select(h, middle.id);
      await deleteSelected(h, middle.id);
      assert.equal(deleteCount(h, middle.id), 1);
      const selected = await h.page.locator('.run-row.selected').getAttribute('data-run-id');
      assert.ok(selected === first.id || selected === last.id, 'deletion must select a neighboring record');
      // The keyboard lands on the run now shown, so it can be read or deleted next, and the address names it. The dialog's
      // close event, which moves it, comes a task after the dialog hides.
      await h.page
        .waitForFunction(
          id =>
            (document.activeElement as HTMLElement | null)?.closest('#run-list') &&
            (document.activeElement as HTMLElement).dataset.runId === id,
          selected,
          { timeout: 0 },
        )
        .catch(() => assert.fail('focus moves to the newly selected run'));
      // The run's own address, or that of its conversation once it opens beside the run.
      await h.page.waitForFunction(
        id => location.search === `?run=${id}` || location.search.startsWith('?chat='),
        selected,
      );
      await refresh(h);
      assert.equal(await h.page.locator(`#run-list [data-run-id="${middle.id}"]`).count(), 0);
      await deleteSelected(h, selected!);
      const finalId = selected === first.id ? last.id : first.id;
      await h.page.locator(`#run-list [data-run-id="${finalId}"].selected`).waitFor({ state: 'attached' });
      await deleteSelected(h, finalId);
      assert.equal(await h.page.locator('#run-list [data-run-id]').count(), 0);
      assert.equal(await h.page.locator('#run-count').textContent(), '0');
      // Nothing is left to search or filter.
      assert.equal(await h.page.locator('.history-tools').isHidden(), true);
      // With the last run gone, its chat returns to a new problem at the root address.
      await h.page.locator('.chat-lean-entry').waitFor({ state: 'attached' });
      await h.page.waitForFunction(() => location.search === '');
      assert.equal(deleteCount(h), 3);
    },
  );

  await scenario('409 and CSRF 403 deletion failures preserve the record and do not replay DELETE', async h => {
    const run = await createRun(h, 'Preserve on delete errors');
    await refresh(h);
    for (const status of [409, 403]) {
      h.intercept = async route => {
        if (!isDelete(route, run.id)) return false;
        if (status === 409) await route.fulfill({ status, json: { error: 'Fixture record is active' } });
        else
          await route.continue({
            headers: { ...route.request().headers(), 'x-csrf-token': 'invalid-delete-fixture-token' },
          });
        return true;
      };
      const before = deleteCount(h, run.id);
      await showDelete(h, run.id);
      await h.page.locator('#confirm-delete').click();
      await h.page.locator('#delete-error').waitFor({ state: 'visible' });
      assert.equal(await h.page.locator(`#run-list [data-run-id="${run.id}"]`).count(), 1);
      await h.page.waitForTimeout(250);
      assert.equal(deleteCount(h, run.id), before + 1);
      await h.page.locator('#cancel-delete').click();
      await ready(h.page);
    }
    h.intercept = undefined;
    await refresh(h);
    assert.equal(await h.page.locator(`#run-list [data-run-id="${run.id}"]`).count(), 1);
  });

  await scenario('A committed DELETE with a lost response is reconciled through GET and never replayed', async h => {
    const run = await createRun(h, 'Delete response lost');
    await refresh(h);
    const committed = deferred();
    h.intercept = async route => {
      if (!isDelete(route, run.id)) return false;
      const response = await route.fetch();
      assert.equal(response.status(), 200);
      committed.resolve();
      await route.abort('failed');
      return true;
    };
    await showDelete(h, run.id);
    const beforeGet = h.requests.filter(request => request.method === 'GET' && request.pathname === '/api/runs').length;
    await h.page.locator('#confirm-delete').click();
    await committed.promise;
    await h.page.locator(`#run-list [data-run-id="${run.id}"]`).waitFor({ state: 'detached' });
    await h.page.locator('#delete-error').waitFor({ state: 'visible' });
    await h.page.locator('#confirm-delete:disabled').waitFor();
    assert.equal(await h.page.locator('#delete-run-dialog[open]').count(), 1);
    await h.page.locator('#cancel-delete:enabled').click();
    await h.page.locator('#delete-run-dialog[open]').waitFor({ state: 'hidden' });
    await ready(h.page);
    await h.page.waitForTimeout(250);
    assert.equal(deleteCount(h, run.id), 1);
    assert.ok(
      h.requests.filter(request => request.method === 'GET' && request.pathname === '/api/runs').length > beforeGet,
    );
    await refresh(h);
    assert.equal(await h.page.locator(`#run-list [data-run-id="${run.id}"]`).count(), 0);
    assert.equal(deleteCount(h, run.id), 1);
  });

  await scenario('A stale in-flight list response cannot resurrect a successfully deleted record', async h => {
    const removed = await createRun(h, 'Delete while an old list is in flight');
    const survivor = await createRun(h, 'Keep this neighboring run');
    await refresh(h);
    await select(h, removed.id);
    const held = deferred(),
      release = deferred(),
      settled = deferred();
    h.releases.push(release.resolve);
    let hold = true;
    h.intercept = async route => {
      if (!isList(route) || !hold) return false;
      hold = false;
      const response = await route.fetch();
      const snapshot = (await response.json()) as { runs: WebRun[] };
      assert.ok(snapshot.runs.some(run => run.id === removed.id));
      held.resolve();
      await release.promise;
      await route.fulfill({ status: 200, json: snapshot }).catch(() => {});
      settled.resolve();
      return true;
    };
    await refreshHistory(h.page);
    await held.promise;
    await deleteSelected(h, removed.id);
    release.resolve();
    await settled.promise;
    await h.page.waitForTimeout(250);
    assert.equal(await h.page.locator(`#run-list [data-run-id="${removed.id}"]`).count(), 0);
    assert.equal(await h.page.locator(`#run-list [data-run-id="${survivor.id}"].selected`).count(), 1);
    await refresh(h);
    assert.equal(await h.page.locator(`#run-list [data-run-id="${removed.id}"]`).count(), 0);
    assert.equal(deleteCount(h, removed.id), 1);
  });

  await scenario(
    'Report summaries, raw JSON and native deletion dialogs fit 320, 375 and 1440 pixel viewports',
    async h => {
      const run = await createRun(
        h,
        `${'Long deletion title '.repeat(5)}${markup}`,
        result(failedReport, 'evaluated_failed'),
      );
      await refresh(h);
      await select(h, run.id);
      for (const width of widths) {
        await h.page.setViewportSize({ width, height: width > 850 ? 900 : 812 });
        await showArtifacts(h.page);
        await h.page.locator('[data-report-view="summary"]').click();
        await assertHorizontalFit(h.page, '.report-summary', width);
        const headingsFit = await h.page.locator('.target-heading').evaluateAll(headings =>
          headings.every(heading => {
            const name = heading.querySelector('code')!.getBoundingClientRect();
            const badge = heading.querySelector('.badge')!.getBoundingClientRect();
            return name.right <= badge.left + 1 || name.top >= badge.bottom || badge.top >= name.bottom;
          }),
        );
        assert.equal(headingsFit, true, `theorem name overlaps status at ${width}px`);
        await screenshot(h.page, `results-${width}-summary.png`);
        await h.page.locator('[data-report-view="json"]').click();
        await assertHorizontalFit(h.page, '.code-scroll.report', width);
        assert.deepEqual(JSON.parse((await h.page.locator('.code-scroll.report code').textContent())!), failedReport);
        await runMenu(h.page, 'delete-run');
        await h.page.locator('#delete-run-dialog[open]').waitFor();
        await assertHorizontalFit(h.page, '#delete-run-dialog', width);
        assert.equal(
          await h.page.locator('#delete-run-dialog').evaluate(dialog => dialog.scrollWidth <= dialog.clientWidth),
          true,
          `dialog contents overflow at ${width}px`,
        );
        for (const id of ['confirm-delete', 'cancel-delete', 'close-delete']) {
          const bounds = await h.page.locator(`#${id}`).boundingBox();
          assert.ok(
            bounds && bounds.y >= 0 && bounds.y + bounds.height <= 812 + (width > 850 ? 88 : 0),
            `${id} outside viewport at ${width}px`,
          );
        }
        await assertNoInjection(h.page);
        await screenshot(h.page, `results-${width}-delete.png`);
        await h.page.locator('#cancel-delete').click();
      }
      assert.equal(deleteCount(h), 0);
    },
  );

  await writeReport('passed');
  console.log(`Results report: ${reportFile}`);
} catch (error) {
  await writeReport('failed', error);
  throw error;
} finally {
  await browser?.close();
  await service.close();
}
