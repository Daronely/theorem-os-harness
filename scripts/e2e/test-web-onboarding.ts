#!/usr/bin/env bun
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Page } from 'playwright';
import { readWebConfig } from '../../apps/web/config';
import { createWebService } from '../../apps/web/server';
import type { WebRunner } from '../../apps/web/runner';
import { webSampleRunId } from '../../apps/web/shared';
import { freePort, settled, startBrowser, ready } from './web-scenario';
import {
  newResearch,
  openModulesTab,
  enterLean,
  showExamples,
  openSample,
  openSettings,
  showArtifacts,
  clickWorkbenchAction,
  openNavigationMenu,
} from './web-ui-controls';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const output = path.join(root, 'out/web-ui-smoke');
await fs.access(path.join(root, 'out/web/app.js')).catch(() => {
  throw new Error('Run bun run build:web before the onboarding check.');
});
await fs.mkdir(output, { recursive: true });
const port = await freePort(),
  origin = `http://127.0.0.1:${port}`;
// No run is ever submitted here; a call to the runner means the sample leaked into real work.
const runner: WebRunner = {
  async readiness() {
    return { ready: true, message: '本地引导验证环境' };
  },
  async run() {
    throw new Error('The onboarding check must not start a run');
  },
  async formalize() {
    throw new Error('The onboarding check must not start formalization');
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
const mark = (check: string) => console.log(`PASS ${check}`);
const noOverflow = (page: Page) => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth);
const writes: string[] = [];

let browser: Awaited<ReturnType<typeof startBrowser>> | undefined;
try {
  browser = await startBrowser(service.server, port);
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => {
    if (message.type() === 'error') errors.push(`${message.text()} (${message.location().url})`);
  });
  page.on('request', request => {
    if (request.method() !== 'GET' && request.url().includes(webSampleRunId))
      writes.push(`${request.method()} ${request.url()}`);
  });
  await page.goto(origin);
  await page.locator('#natural-research #formalize-original').waitFor();
  assert.equal(await page.locator('#formalize-original').inputValue(), '');
  assert.equal(await page.locator('#formalize-settings').evaluate(node => (node as HTMLDetailsElement).open), false);
  for (const selector of [
    '#formalize-example',
    '#formalize-environment',
    '#formalize-effort',
    '#formalize-key',
    '#formalize-budget',
    '#open-research-examples',
  ])
    assert.equal(
      await page.locator(selector).isHidden(),
      true,
      `default composer must keep ${selector} out of the initial view`,
    );
  assert.equal(await page.locator('#open-natural-language').getAttribute('aria-pressed'), 'true');
  assert.equal(await page.locator('#submission-readiness').isHidden(), true);
  assert.equal(await page.locator('#source-validation').isHidden(), true);
  assert.equal(
    await page.locator('#source').evaluate(node => (node as HTMLTextAreaElement).validity.customError),
    false,
  );
  assert.equal(await page.locator('#submit-run').isDisabled(), true);
  assert.equal(await page.locator('#source').isDisabled(), true);
  assert.equal(await page.locator('#settings-submit').isDisabled(), true);
  await clickWorkbenchAction(page, '#open-settings');
  await page.waitForFunction(() => document.activeElement?.id === 'formalize-key');
  assert.equal(await page.locator('#formalize-settings').evaluate(node => (node as HTMLDetailsElement).open), true);
  assert.equal(await page.locator('#formalize-key').isVisible(), true);
  assert.equal(
    await page.locator('#run-settings').isHidden(),
    true,
    'default settings must stay with the natural-language form',
  );
  await page.locator('#formalize-settings > summary').click();
  await page.locator('#formalize-original').fill('A temporary natural-language problem.');
  await page.locator('#topbar-draft').click();
  await page.waitForFunction(() => (document.querySelector('#formalize-original') as HTMLTextAreaElement).value === '');
  assert.equal(await page.locator('#formalize-settings').evaluate(node => (node as HTMLDetailsElement).open), false);
  mark(
    'default mode starts with a blank composer, opens connection settings on demand, and new research clears the original',
  );

  await enterLean(page);
  await ready(page);
  assert.equal(await page.locator('#source').inputValue(), '');
  await page.locator('#submit-run').click();
  await page.locator('#source-validation:not([hidden])').waitFor();
  assert.match(await page.locator('#source-validation').innerText(), /请填写.*Lean 源码/u);
  assert.equal(await page.locator('#source').evaluate(node => node === document.activeElement), true);
  await clickWorkbenchAction(page, '#open-settings');
  await page.locator('#run-settings[open]').waitFor();
  // Invoke the same mode action while the modal is open to verify it closes the obsolete configuration.
  await page.locator('#open-natural-language').evaluate(button => (button as HTMLButtonElement).click());
  await page.locator('#run-settings').waitFor({ state: 'hidden' });
  assert.equal(await page.locator('#source-validation').isHidden(), true);
  assert.equal(
    await page.locator('#source').evaluate(node => (node as HTMLTextAreaElement).validity.customError),
    false,
  );
  assert.equal(await page.locator('#submission-readiness').isHidden(), true);
  assert.equal(await page.locator('#settings-submit').isDisabled(), true);
  assert.equal(await page.locator('#submit-run').isDisabled(), true);
  assert.equal(await page.locator('#source').isDisabled(), true);
  mark(
    'default settings use the natural-language form; only advanced mode validates Lean, and changing modes closes stale settings',
  );

  await page.reload();
  await page.locator('#natural-research #formalize-original').waitFor();
  await enterLean(page);
  await ready(page);

  // A new visitor sees the three steps, the sample entry and the glossary link.
  await showExamples(page);
  const welcome = page.locator('.chat-welcome[data-first-run="true"]');
  await welcome.waitFor();
  assert.deepEqual(await welcome.locator('.welcome-steps strong').allInnerTexts(), [
    '写下原题',
    '连接模型',
    '等待验收',
  ]);
  assert.match(await page.locator('.welcome-sample').innerText(), /先看一次完整运行[\s\S]*无需 API Key/u);
  assert.equal(
    await page.locator('#conversation-scroll').evaluate(scroll => scroll.scrollTop),
    0,
    'The welcome opens scrolled past its heading',
  );
  await settled(page);
  await page.screenshot({ path: path.join(output, 'onboarding-welcome-1440.png') });
  mark('a first visit explains the three steps and offers the sample run');

  // The sample opens without a key, says it is read-only, and offers no destructive or sharing action.
  await openSample(page);
  assert.equal(new URL(page.url()).searchParams.has('sample'), true, 'The sample has its own address');
  assert.match(await page.locator('[data-sample-badge]').innerText(), /示例 · 只读/u);
  assert.equal(await page.locator('#detail-tab-result').getAttribute('aria-selected'), 'true');
  for (const action of ['delete-run', 'cancel', 'share-run'])
    assert.equal(await page.locator(`[data-action="${action}"]`).count(), 0, `Sample offers ${action}`);
  assert.match(await page.locator('[data-action="reuse-run"]').innerText(), /用这道题开始研究/u);
  assert.match(await page.locator('#detail-panel').innerText(), /完整原题已通过独立验收/u);
  await page.locator('#detail-panel .result-verdict [data-term="acceptance"]').waitFor();
  assert.equal(await field(page, 'api-key'), '');
  await settled(page);
  await page.screenshot({ path: path.join(output, 'onboarding-sample-1440.png') });
  mark('the sample opens without an API key as a read-only accepted run');

  // Every tab renders the recording; collaboration shows the plan and hides archiving.
  for (const tab of ['trajectory', 'collaboration', 'source', 'events', 'modules']) {
    if (tab === 'modules') await openModulesTab(page);
    else await page.locator(`#detail-tab-${tab}`).click();
    await page.locator(`#detail-panel[data-tab="${tab}"]`).waitFor();
  }
  // A first visit sees the simple layer: the outcome, task graph and navigation to the full reading sections.
  await page.locator('#detail-tab-collaboration').click();
  await page.locator('.collab-now-ended [data-collab-open-report]').waitFor();
  assert.equal(
    await page.locator('.collab-agent-route .agent-route-lane').count(),
    3,
    'The simple layer draws one route lane per sample Agent',
  );
  assert.equal(
    await page.locator('.collab-graph').isVisible(),
    true,
    'The simple layer keeps the task graph of a planned run',
  );
  assert.equal(await page.locator('.collab-inspector').isHidden(), true, 'The simple layer shows the task inspector');
  assert.equal(
    await page.locator('.collab-navigation').isVisible(),
    true,
    'The simple layer keeps section navigation visible',
  );
  await page.locator('.collab-detail-toggle [data-collab-detail="full"]').click();
  await page.locator('.collab-surface [data-collab-task]').first().waitFor();
  assert.equal(await page.locator('[data-collab-archive]').isHidden(), true);
  assert.equal(await page.locator('[data-collab-plan]').isDisabled(), true);
  assert.ok(
    !(await page.locator('.collab-surface').innerText()).includes('连接中断'),
    'Sample collaboration claims a lost connection',
  );
  await settled(page);
  await page.screenshot({ path: path.join(output, 'onboarding-sample-collaboration-1440.png') });
  mark('each tab renders the sample, and collaboration stays read-only without claiming a disconnect');

  // A term hint opens a tip, keeps focus on its button and closes on Escape; the tip links to the glossary.
  const hint = page.locator('.collab-surface [data-term="plan"]');
  await hint.click();
  const tip = page.locator('#term-tip');
  await tip.waitFor({ state: 'visible' });
  assert.equal(await hint.getAttribute('aria-expanded'), 'true');
  assert.match(await tip.innerText(), /任务计划/u);
  await page.keyboard.press('Escape');
  await tip.waitFor({ state: 'hidden' });
  assert.equal(await hint.evaluate(button => button === document.activeElement), true);
  await hint.press('Enter');
  await tip.waitFor({ state: 'visible' });
  await tip.getByRole('button', { name: '全部术语' }).click();
  await page.locator('#glossary-dialog[open]').waitFor();
  assert.equal(await page.locator('#term-plan').getAttribute('data-current'), 'true');
  assert.match(await page.locator('#glossary-dialog').innerText(), /独立验收[\s\S]*隔离/u);
  const glossaryFeedback = new URL((await page.locator('#glossary-dialog a[data-feedback]').getAttribute('href'))!);
  assert.equal(glossaryFeedback.pathname, '/feedback.html');
  assert.equal(glossaryFeedback.searchParams.get('area'), 'workbench');
  await settled(page);
  assert.ok(
    (await page.locator('#close-glossary').isVisible()) &&
      (await page.locator('#close-glossary').boundingBox())!.y >= 0,
    'Glossary scrolled its close button away',
  );
  await page.screenshot({ path: path.join(output, 'onboarding-glossary-1440.png') });
  await page.keyboard.press('Escape');
  await page.locator('#glossary-dialog').waitFor({ state: 'hidden' });
  mark('a term tip is keyboard operable, and its glossary link opens at that term');

  // Inside a modal dialog the tip still shows above it, and Escape closes the tip before the dialog.
  // In a run, 设置 opens the chat's connection settings; the run settings belong to the Lean editor.
  await openSettings(page);
  const coordination = page.locator('#run-settings [data-term="coordination"]');
  await coordination.scrollIntoViewIfNeeded();
  await coordination.click();
  await tip.waitFor({ state: 'visible' });
  assert.equal(await tip.evaluate(element => element.closest('dialog')?.id), 'run-settings');
  const box = (await coordination.boundingBox())!;
  const covering = await page.evaluate(
    ([x, y]) => document.elementFromPoint(x, y)?.closest('#term-tip') !== null,
    [box.x + box.width / 2, box.y + box.height + 20],
  );
  assert.ok(covering || (await tip.boundingBox())!.y < box.y, 'Tip is not shown next to its button inside the dialog');
  await page.keyboard.press('Escape');
  await tip.waitFor({ state: 'hidden' });
  assert.equal(await page.locator('#run-settings').evaluate(dialog => (dialog as HTMLDialogElement).open), true);
  await page.locator('#close-settings').click();
  mark('a tip inside the settings dialog shows above it and Escape closes only the tip');

  // Reusing the sample fills a draft; the key stays empty and the saved position still points nowhere.
  // Settings opened the new-research page, so the sample is opened again first.
  const connection = {
    provider: await field(page, 'provider'),
    model: await field(page, 'model'),
    effort: await field(page, 'effort'),
  };
  await openSample(page);
  await page.locator('[data-action="reuse-run"]').click();
  await page.locator('body[data-view="draft"]').waitFor({ state: 'attached' });
  assert.match(await field(page, 'task'), /自然数加法定理/u);
  assert.equal(await field(page, 'api-key'), '');
  assert.deepEqual(
    { provider: await field(page, 'provider'), model: await field(page, 'model'), effort: await field(page, 'effort') },
    connection,
    "Reusing the sample replaced the visitor's model connection",
  );
  const resume = await page.evaluate(() => localStorage.getItem('theorem-os.web-resume.v1'));
  assert.equal(resume, null, 'The sample must not become the resumed run');
  await page.locator('#run-settings[open]').waitFor();
  assert.equal(await page.locator('#api-key').evaluate(input => input === document.activeElement), true);
  await page.locator('#close-settings').click();
  await page.locator('#run-settings').waitFor({ state: 'hidden' });
  mark('reusing the sample opens a draft at the empty API key with its task filled, and leaves no resume entry');

  // The glossary and the sample are reachable from the command palette.
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+K' : 'Control+K');
  await page.locator('#palette-open-glossary').click();
  await page.locator('#glossary-dialog[open]').waitFor();
  await page.locator('#close-glossary').click();
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+K' : 'Control+K');
  await page.locator('#command-palette[open] input').fill('示例');
  await page.locator('#palette-open-sample').click();
  await page.locator('[data-sample-badge]').waitFor({ state: 'attached' });
  // The palette's feedback command opens the prefilled site form in a new tab.
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+K' : 'Control+K');
  await page.locator('#command-palette[open] input').fill('反馈');
  await context.route('https://theoremos.top/**', route =>
    route.fulfill({ status: 200, contentType: 'text/html', body: '<title>feedback</title>' }),
  );
  const [feedbackTab] = await Promise.all([
    context.waitForEvent('page'),
    page.locator('#palette-send-feedback').click(),
  ]);
  const opened = new URL(feedbackTab.url());
  assert.equal(opened.pathname, '/feedback.html');
  assert.match(opened.searchParams.get('environment')!, /^TheoremOS workbench · .+ · zh · web [a-f0-9]+$/u);
  await feedbackTab.close();
  mark('the palette opens the glossary, the sample and the feedback form');

  // Back from a new draft returns to the sample, and a reload of its address keeps it.
  await newResearch(page);
  await page.waitForFunction(() => document.body.dataset.view === 'draft' && location.search === '');
  await page.goBack();
  await page.locator('[data-sample-badge]').waitFor({ state: 'attached' });
  assert.equal(new URL(page.url()).searchParams.has('sample'), true);
  await page.reload();
  await page.locator('[data-sample-badge]').waitFor({ state: 'attached' });
  assert.equal(new URL(page.url()).searchParams.has('sample'), true);
  mark('the sample keeps its ?sample address through Back and a reload');

  // A phone turned sideways (812×375): the run page scrolls as a whole with its tabs pinned, and 提交 is reachable on the draft.
  await page.setViewportSize({ width: 812, height: 375 });
  await showArtifacts(page);
  await settled(page);
  const pinned = await page.evaluate(() => {
    const detail = document.querySelector<HTMLElement>('#run-detail')!;
    detail.scrollTop = 400;
    const tabs = document.querySelector<HTMLElement>('#run-detail > .detail-tabs')!.getBoundingClientRect();
    const panel = document.querySelector<HTMLElement>('#detail-panel')!.getBoundingClientRect();
    return {
      scrolled: detail.scrollTop,
      tabsTop: tabs.top,
      detailTop: detail.getBoundingClientRect().top,
      panel: Math.min(innerHeight, panel.bottom) - Math.max(tabs.bottom, panel.top),
    };
  });
  assert.ok(
    pinned.scrolled > 0 && Math.abs(pinned.tabsTop - pinned.detailTop) <= 1 && pinned.panel >= 190,
    `short run page: ${JSON.stringify(pinned)}`,
  );
  await page.screenshot({ path: path.join(output, 'onboarding-sample-812x375.png') });
  await newResearch(page);
  // The wheel, as a finger would: a composer cut off by overflow:hidden only scrolls for focus, never for the reader.
  await page.mouse.move(400, 200);
  for (let step = 0; step < 20; step++) {
    const visible = await page.locator('#submit-run').evaluate(button => {
      const box = button.getBoundingClientRect();
      return box.top >= 0 && box.bottom <= innerHeight;
    });
    if (visible) break;
    await page.mouse.wheel(0, 200);
  }
  await page
    .waitForFunction(
      () => {
        const box = document.querySelector('#submit-run')!.getBoundingClientRect();
        return box.top >= 0 && box.bottom <= innerHeight;
      },
      undefined,
      { timeout: 2000 },
    )
    .catch(() => {
      throw new Error('提交 cannot be scrolled into a short window');
    });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goBack();
  await page.locator('[data-sample-badge]').waitFor({ state: 'attached' });
  mark('in a short landscape window the run page scrolls with pinned tabs and the draft scrolls to 提交');

  for (const width of [375, 320]) {
    await page.setViewportSize({ width, height: 760 });
    await settled(page);
    assert.ok(await noOverflow(page), `Sample overflows at ${width}px`);
    await page.screenshot({ path: path.join(output, `onboarding-sample-${width}.png`) });
  }
  await newResearch(page);
  const fresh = await context.newPage();
  await fresh.setViewportSize({ width: 320, height: 760 });
  await fresh.goto(origin);
  await enterLean(fresh);
  await showExamples(fresh);
  await fresh.locator('.chat-welcome[data-first-run="true"]').waitFor();
  await settled(fresh);
  assert.ok(await noOverflow(fresh), 'Welcome overflows at 320px');
  const bar = await fresh.evaluate(() =>
    [...document.querySelectorAll('#workbench-home, .topbar-primary .topbar-control, [data-navigation-toggle]')].every(
      control => {
        const box = control.getBoundingClientRect();
        return box.width > 0 && box.left >= 0 && box.right <= innerWidth;
      },
    ),
  );
  assert.ok(bar, 'Top bar controls are clipped at 320px');
  const menu = await openNavigationMenu(fresh);
  const menuFits = await menu.locator('[data-navigation-panel]').evaluate(panel => {
    const box = panel.getBoundingClientRect();
    return (
      box.left >= 0 &&
      box.right <= innerWidth &&
      [...panel.querySelectorAll('a, button')].every(control => {
        const target = control.getBoundingClientRect();
        return target.left >= 0 && target.right <= innerWidth && target.height >= 44;
      })
    );
  });
  assert.ok(menuFits, 'Navigation menu or its touch targets are clipped at 320px');
  await fresh.keyboard.press('Escape');
  await fresh.screenshot({ path: path.join(output, 'onboarding-welcome-320.png'), fullPage: true });
  mark('welcome and sample fit 375px and 320px without horizontal overflow');

  assert.deepEqual(writes, [], 'The sample run received a write request');
  assert.equal((await (await fresh.request.get(`${origin}/api/runs`)).json()).runs.length, 0);
  assert.deepEqual(errors, []);
  console.log(
    'Onboarding checks passed: first-run steps, read-only sample, tabs, term tips, glossary, reuse and narrow layout.',
  );
} finally {
  await browser?.close();
  await service.close();
}

function field(page: Page, id: string) {
  return page.locator(`#${id}`).inputValue();
}
