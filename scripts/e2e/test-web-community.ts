#!/usr/bin/env bun
// A disposable service on built assets (run build:web first): email login is logged locally, the Lean checker is a stand-in,
// and no model, sandbox or production data is used.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { chromium, type Page } from 'playwright';
import { readWebConfig } from '../../apps/web/config';
import type { WebPrecheckRunner } from '../../apps/web/precheck';
import type { WebRunner } from '../../apps/web/runner';
import { createWebService } from '../../apps/web/server';
import type { WorkerInput, WorkerMessage } from '../../apps/web/shared';

const root = path.resolve(import.meta.dirname, '../..'),
  staticRoot = path.join(root, 'out/web');
const output = process.env.THEOREMOS_TEST_OUTPUT ?? path.join(root, 'out/product-continuity/community');
assert.ok(fs.existsSync(path.join(staticRoot, 'community.html')), 'Run bun run build:web first.');
fs.mkdirSync(output, { recursive: true });
const data = fs.mkdtempSync(path.join(os.tmpdir(), 'theoremos-community-'));
/** Accepts a proof when it ends in `trivial`, the way the sandbox would accept a real one. */
const check: WebPrecheckRunner = async input =>
  !input.candidateTarget
    ? { output: '', exitCode: 0, timedOut: false }
    : input.source.includes('trivial')
      ? { output: '', exitCode: 0, timedOut: false, checkedTarget: input.candidateTarget.name }
      : {
          output: JSON.stringify({ severity: 'error', pos: { line: 4, column: 2 }, data: 'simp made no progress' }),
          exitCode: 1,
          timedOut: false,
        };
const runner: WebRunner & { check: WebPrecheckRunner } = {
  async readiness() {
    return { ready: true, message: 'ready' };
  },
  async run(_value: WorkerInput, send: (message: WorkerMessage) => void) {
    send({ type: 'result', result: { status: 'evaluated_failed', proof: '', report: {} } });
  },
  check,
};
const reservation = net.createServer();
await new Promise<void>(resolve => reservation.listen(0, '127.0.0.1', resolve));
const port = (reservation.address() as net.AddressInfo).port;
await new Promise<void>(resolve => reservation.close(() => resolve()));
const origin = `http://127.0.0.1:${port}`,
  mail: { text: string }[] = [];
const config = {
  ...readWebConfig({
    THEOREMOS_WEB_AUTH: 'email',
    THEOREMOS_WEB_SMTP_URL: 'log:',
    THEOREMOS_WEB_ADMINS: 'admin@example.org',
    THEOREMOS_WEB_ALLOWLIST: 'bob@example.org',
    THEOREMOS_WEB_DATA_ROOT: data,
    THEOREMOS_WEB_PORT: String(port),
    THEOREMOS_WEB_PUBLIC_URL: origin,
  }),
  staticRoot,
};
const service = createWebService(config, runner, {
  mailer: async message => {
    mail.push(message);
  },
  captchaAnswer: () => '12345',
});
await new Promise<void>(resolve => service.server.listen(port, '127.0.0.1', resolve));

type Client = { cookie: string; csrf: string };
const api = (route: string, client?: Client, body?: unknown) =>
  fetch(`${origin}${route}`, {
    method: body === undefined ? 'GET' : 'POST',
    headers: {
      ...(client ? { Cookie: client.cookie, 'X-CSRF-Token': client.csrf } : {}),
      ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
async function login(email: string): Promise<Client> {
  const first = await api('/api/session');
  const anonymous = { cookie: first.headers.get('set-cookie')!.split(';')[0]!, csrf: (await first.json()).csrfToken };
  const { id } = await (await api('/api/auth/captcha', anonymous, {})).json();
  assert.equal((await api('/api/auth/code', anonymous, { email, captchaId: id, captcha: '12345' })).status, 200);
  const verified = await api('/api/auth/verify', anonymous, { email, code: mail.at(-1)!.text.match(/\b\d{6}\b/u)![0] });
  return { cookie: verified.headers.get('set-cookie')!.split(';')[0]!, csrf: (await verified.json()).csrfToken };
}
const errors: string[] = [];
const browser = await chromium.launch({ headless: true });
let failure: unknown;
try {
  const admin = await login('admin@example.org'),
    bob = await login('bob@example.org');
  for (const [title, statement] of [
    ['Addition commutes on two numbers', '∀ a b : Nat, a + b = b + a'],
    ['A warm-up', 'True'],
    ['Doubling is adding', '∀ n : Nat, 2 * n = n + n'],
  ] as const)
    assert.equal(
      (
        await api('/api/community/tasks', admin, {
          title,
          environment: 'standard',
          statement,
          description: 'Prove the goal in Lean core.',
          tags: ['warm-up'],
        })
      ).status,
      201,
    );
  assert.equal((await api('/api/community/profile', bob, { handle: 'bob' })).status, 200);
  const visit = async (
    client: Client | undefined,
    language: string,
    width: number,
    hash: string,
    name: string,
    act?: (page: Page) => Promise<void>,
    colorScheme: 'light' | 'dark' = 'light',
  ) => {
    const context = await browser.newContext({
      viewport: { width, height: 1000 },
      reducedMotion: 'reduce',
      colorScheme,
    });
    if (client)
      await context.addCookies([
        { name: client.cookie.split('=')[0]!, value: client.cookie.slice(client.cookie.indexOf('=') + 1), url: origin },
      ]);
    const page = await context.newPage(),
      label = `${name}-${language}-${width}${colorScheme === 'dark' ? '-dark' : ''}`;
    page.on('pageerror', error => errors.push(`${label}: ${error.message}`));
    page.on('response', response => {
      if (response.status() >= 400 && !response.url().endsWith('/api/community/me'))
        errors.push(`${label}: ${response.status()} ${response.url()}`);
    });
    await page.goto(`${origin}/community.html?lang=${language}${hash}`);
    await page.waitForSelector('[data-community]');
    await act?.(page);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), `Overflow: ${label}`);
    assert.ok(
      await page.locator('.community-tabs').evaluate(tabs => tabs.scrollWidth <= tabs.clientWidth + 1),
      `Tabs scroll: ${label}`,
    );
    await page.evaluate(() => scrollTo(0, 0)); // a fixed skip link parked above a scrolled viewport would otherwise land inside the full-page capture
    await page.screenshot({ path: path.join(output, `${label}.png`), fullPage: true });
    await context.close();
  };
  for (const language of ['zh', 'en'])
    for (const width of [1440, 390, 320])
      await visit(undefined, language, width, '', 'tasks', async page => {
        assert.equal(
          await page.locator('.community-guide').evaluate(guide => (guide as HTMLDetailsElement).open),
          width > 820,
          'the join guide starts open for a visitor on a wide screen',
        );
        assert.equal(await page.locator('.community-latest').count(), 0);
      });
  // A signed-in solver gets a token, opens a problem, claims it and has a proof checked from the page.
  await visit(bob, 'zh', 1440, '#join', 'join', async page => {
    await page.getByRole('button', { name: '生成令牌' }).click();
    assert.match(await page.locator('.community-token code').innerText(), /^tosc_[a-f0-9]{64}$/u);
    assert.match(
      await page.locator('.community-join pre').innerText(),
      /Authorization: Bearer \$THEOREMOS_COMMUNITY_TOKEN/u,
    );
  });
  // An open problem as a signed-in solver sees it, before any claim, in both themes.
  for (const colorScheme of ['light', 'dark'] as const)
    await visit(
      bob,
      'zh',
      1440,
      '#task-T1',
      'open',
      async page => {
        await page.getByRole('button', { name: '认领', exact: true }).waitFor();
      },
      colorScheme,
    );
  await visit(bob, 'en', 390, '#task-T1', 'open', async page => {
    await page.getByRole('button', { name: 'Claim', exact: true }).waitFor();
  });
  await visit(bob, 'zh', 1440, '#task-T2', 'detail', async page => {
    const proof = page.locator('.community-work textarea');
    const attempt = 'import TheoremOSCommunity.T2\n\ntheorem solution : TheoremOSCommunity.T2.Goal := by\n  simp\n';
    await proof.fill(attempt);
    await page.getByRole('button', { name: '认领', exact: true }).click();
    await page.getByRole('button', { name: '续期认领' }).waitFor();
    await page.getByRole('button', { name: '放弃', exact: true }).click();
    await page.getByRole('button', { name: '认领', exact: true }).waitFor();
    assert.equal(await proof.inputValue(), attempt, 'Refreshing the claim must retain the proof draft');
    await page.getByRole('button', { name: '提交校验' }).click();
    await page.locator('.community-submissions .is-rejected').waitFor({ timeout: 20_000 });
    await proof.fill(
      'import TheoremOSCommunity.T2\n\ntheorem solution : TheoremOSCommunity.T2.Goal := by\n  trivial\n',
    );
    await page.getByRole('button', { name: '提交校验' }).click();
    await page.locator('.community-submissions .is-accepted').waitFor({ timeout: 20_000 });
    assert.match(await page.locator('.community-submissions').innerText(), /simp made no progress/u);
  });
  // Enough claim/release churn to push the activity feed past one page.
  for (let index = 0; index < 8; index++)
    for (const action of ['claim', 'release'])
      assert.equal((await api(`/api/community/tasks/T1/${action}`, bob, {})).status, 200);
  await visit(undefined, 'en', 1440, '', 'pulse', async page => {
    assert.equal(await page.locator('.community-progress output').innerText(), '1 / 3');
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin });
    await page.getByRole('button', { name: 'Copy instructions' }).click();
    await page.locator('.community-steps [role=status]', { hasText: 'Copied.' }).waitFor();
    assert.match(await page.evaluate(() => navigator.clipboard.readText()), /THEOREMOS_COMMUNITY_TOKEN/u);
    assert.match(await page.locator('.community-latest').innerText(), /Latest check[\s\S]*Accepted[\s\S]*T2 · bob/u);
    await page.locator('.community-latest').click();
    await page.getByRole('heading', { name: 'A warm-up' }).waitFor();
  });
  for (const width of [1440, 390]) {
    await visit(undefined, 'zh', width, '#boards', 'boards', async page => {
      assert.match(await page.locator('.community-board').first().innerText(), /bob/u);
      await page.getByRole('button', { name: '最近 7 天' }).click();
      assert.match(await page.locator('.community-board').first().innerText(), /bob/u);
      assert.equal(await page.locator('.community-rank').innerText(), '#2');
    });
    await visit(
      undefined,
      'zh',
      width,
      '#tasks',
      'solved',
      async page => {
        await page.getByRole('button', { name: /^全部/u }).click();
      },
      width === 1440 ? 'dark' : 'light',
    );
    await visit(undefined, 'en', width, '#activity', 'activity', async page => {
      assert.match(await page.locator('.community-activity').innerText(), /released/u);
      assert.equal(await page.locator('.community-pager span').innerText(), '1 / 2');
      await page.getByRole('button', { name: 'Next page' }).click();
      assert.equal(await page.locator('.community-pager span').innerText(), '2 / 2');
      assert.match(await page.locator('.community-activity').innerText(), /published/u);
      await page.getByRole('button', { name: /^Check results/u }).click();
      assert.equal(await page.locator('.community-pager').count(), 0);
      assert.deepEqual(
        await page.locator('.community-activity li').evaluateAll(items => items.map(item => item.className)),
        ['is-accepted', 'is-rejected'],
      );
    });
  }
  // Rows, tabs and activity links are real history entries: Back returns to where the reader was, with focus on what they opened.
  await visit(undefined, 'en', 1440, '', 'navigate', async page => {
    await page.locator('[data-task="T1"]').click();
    await page.locator('.community-detail h2:focus').waitFor();
    await page.goBack();
    await page.locator('[data-task="T1"]:focus').waitFor();
    await page.getByRole('tab', { name: 'Problems' }).focus();
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await page.getByRole('tab', { name: 'Activity', selected: true }).and(page.locator(':focus')).waitFor();
    assert.equal(new URL(page.url()).hash, '#activity');
    await page.locator('.community-activity .community-link', { hasText: 'T2' }).first().click();
    await page.getByRole('heading', { name: 'A warm-up' }).waitFor();
    await page.goBack();
    await page.locator('.community-activity').waitFor();
    await page.goBack();
    await page.goBack();
    await page.getByRole('tab', { name: 'Problems', selected: true }).waitFor();
    await page.getByRole('button', { name: /^All/u, pressed: true }).click(); // opening the solved T2 widened the filter so its row is there to return to
  });
  await visit(admin, 'zh', 1440, '#join', 'admin', async page => {
    await page.locator('.community-publish').waitFor();
    await page.getByLabel('标题').fill('Zero is a right identity');
    await page.getByLabel('目标命题（Goal : Prop 的右边）').fill('∀ n : Nat, n + 0 = n');
    await page.getByRole('button', { name: '编译并发布' }).click();
    await page.getByRole('heading', { name: 'Zero is a right identity' }).waitFor({ timeout: 20_000 });
    assert.equal(new URL(page.url()).hash, '#task-T4');
  });
  const overview = await (await api('/api/community/overview')).text();
  assert.doesNotMatch(overview, /example\.org/u);
  assert.deepEqual(errors, []);
  console.log(`Community page checks passed; screenshots in ${output}`);
} catch (error) {
  failure = error;
}
await browser.close();
await service.close();
fs.rmSync(data, { recursive: true, force: true });
if (failure) {
  console.error(errors.join('\n'));
  throw failure;
}
