#!/usr/bin/env bun
// Real login and navigation on disposable local services; no external mail, model, Lean or task execution.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { chromium } from 'playwright';
import { readWebConfig } from '../../apps/web/config';
import type { WebConversation } from '../../apps/web/conversationTypes';
import { localeStorageKey } from '../../apps/web/i18n';
import type { WebRunner } from '../../apps/web/runner';
import { createWebService } from '../../apps/web/server';
import { loginHref } from '../../apps/web/shared';
import { audit } from './web-a11y';
import { freePort } from './web-scenario';

const root = path.resolve(import.meta.dirname, '../..'),
  output = path.join(root, 'out/web-research-login-navigation');
await fs.access(path.join(root, 'out/web/login.js'));
await fs.mkdir(output, { recursive: true });
const temporary = await fs.mkdtemp(path.join(os.tmpdir(), 'theoremos-research-navigation-'));
const port = await freePort(),
  origin = `http://127.0.0.1:${port}`;
const mail: { to: string; text: string }[] = [],
  forbiddenCalls: string[] = [],
  external: string[] = [],
  writes: string[] = [],
  errors: string[] = [];
const forbidden = (name: string): never => {
  forbiddenCalls.push(name);
  throw new Error(`Navigation cannot invoke runner.${name}`);
};
const runner: WebRunner = {
  async readiness() {
    return { ready: true, message: 'Local login and navigation fixture' };
  },
  async run() {
    return forbidden('run');
  },
  async formalize() {
    return forbidden('formalize');
  },
  async check() {
    return forbidden('check');
  },
  async command() {
    return forbidden('command');
  },
  async explain() {
    return forbidden('explain');
  },
};
const config = readWebConfig({
  THEOREMOS_WEB_PORT: String(port),
  THEOREMOS_WEB_PUBLIC_URL: origin,
  THEOREMOS_WEB_STATIC_ROOT: path.join(root, 'out/web'),
  THEOREMOS_WEB_DATA_ROOT: temporary,
  THEOREMOS_WEB_AUTH: 'email',
  THEOREMOS_WEB_SMTP_URL: 'log:',
  THEOREMOS_WEB_ALLOWLIST: 'navigation@example.org',
});
const service = createWebService(config, runner, {
  sample: null,
  captchaAnswer: () => '24680',
  mailer: async message => {
    mail.push(message);
  },
});
const colleagueOwner = 'navigation-colleague';
const colleague = service.research.projects.saveProfile(colleagueOwner, {
  requestId: 'colleague',
  expectedRevision: 0,
  displayName: '林若水',
  fields: ['Algebra', 'Galois theory'],
  bio: '研究 Galois 域扩张。',
  visibility: 'public',
});
const colleagueProject = service.research.projects.create(colleagueOwner, {
  requestId: 'colleague-project',
  title: '域扩张合作题目',
  fields: ['Algebra'],
  visibility: 'public',
});
for (let index = 1; index < 14; index++)
  service.research.projects.saveProfile(`navigation-peer-${index}`, {
    requestId: `peer-${index}`,
    expectedRevision: 0,
    displayName: `代数同行 ${index}`,
    fields: ['Algebra'],
    bio: '研究域扩张。',
    visibility: 'public',
  });
let allowProjectCreate = false;
const projectWrites: string[] = [];
service.server.requestTimeout = 0;
service.server.headersTimeout = 0;
service.server.setTimeout(0);
await new Promise<void>((resolve, reject) => {
  service.server.once('error', reject);
  service.server.listen(port, '127.0.0.1', resolve);
});
const browser = await chromium.launch({ headless: true, timeout: 0 });
const context = await browser.newContext({
  locale: 'zh-CN',
  viewport: { width: 1440, height: 1000 },
  reducedMotion: 'reduce',
});
context.setDefaultTimeout(0);
context.setDefaultNavigationTimeout(0);
await context.addInitScript(key => localStorage.setItem(key, 'zh'), localeStorageKey);
const chatId = crypto.randomUUID(),
  savedAt = '2026-11-10T07:00:00.000Z';
const conversation: WebConversation = {
  id: chatId,
  title: 'Retained navigation conversation',
  createdAt: savedAt,
  updatedAt: savedAt,
  messages: [
    {
      id: crypto.randomUUID(),
      role: 'user',
      kind: 'text',
      text: 'Return to this existing conversation without starting any research.',
      createdAt: savedAt,
      status: 'complete',
    },
  ],
};
await context.route('**/*', async route => {
  const request = route.request(),
    url = new URL(request.url());
  if (url.origin !== origin) {
    external.push(request.url());
    await route.abort();
    return;
  }
  if (allowProjectCreate && request.method() === 'POST' && url.pathname === '/api/research/theorems') {
    projectWrites.push(url.pathname);
    await route.continue();
    return;
  }
  if (!['GET', 'HEAD'].includes(request.method()) && !url.pathname.startsWith('/api/auth/')) {
    writes.push(`${request.method()} ${url.pathname}`);
    await route.abort();
    return;
  }
  if (url.pathname === `/api/conversations/${chatId}`) {
    await route.fulfill({ json: { conversation } });
    return;
  }
  if (url.pathname === '/api/conversations' && request.method() === 'GET') {
    const { messages: _, ...summary } = conversation;
    await route.fulfill({ json: { conversations: [{ ...summary, answering: false }] } });
    return;
  }
  await route.continue();
});
const page = await context.newPage();
page.on('pageerror', error => errors.push(error.message));
const checks: string[] = [],
  screenshots: string[] = [];
const mark = (name: string) => {
  checks.push(name);
  console.log(`PASS ${name}`);
};
async function screenshot(name: string, fullPage = true) {
  await page.screenshot({ path: path.join(output, name), fullPage, timeout: 0 });
  screenshots.push(name);
}
async function returned(target: string) {
  const expected = new URL(target, origin);
  await page.waitForURL(
    url => url.pathname === expected.pathname && url.search === expected.search && url.hash === expected.hash,
    { timeout: 0 },
  );
  assert.equal(new URL(page.url()).origin, origin);
  await page.locator('.research-shell').waitFor({ timeout: 0 });
}
async function logout() {
  const response = await page.request.get(origin + '/api/session', { timeout: 0 });
  const session = await response.json();
  const result = await page.request.post(origin + '/api/auth/logout', {
    timeout: 0,
    headers: { 'X-CSRF-Token': session.csrfToken },
    data: {},
  });
  assert.equal(result.status(), 200);
}
async function fit() {
  await page.evaluate(
    () => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  );
  assert.equal(
    await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
    true,
    'navigation fits the viewport',
  );
  assert.deepEqual(await audit(page), []);
}
const labels = ['工作台', '我的研究', '定理', '数学家', '数学库'];
async function navigation() {
  const menu = page.locator('[data-navigation-menu]');
  if (!(await menu.evaluate((element: HTMLDetailsElement) => element.open)))
    await menu.locator('[data-navigation-toggle]').click();
  const panel = menu.locator('[data-navigation-panel]');
  await panel.waitFor({ timeout: 0 });
  return panel.locator('nav');
}
let failure: unknown;
try {
  const theoremTarget =
    '/theorems.html?q=Galois+groups&field=algebra&sort=updated&offset=20&create=1&person=example-researcher#new-theorem';
  await page.goto(origin + loginHref(theoremTarget), { timeout: 0 });
  await page.locator('#send-code:enabled').waitFor({ timeout: 0 });
  await page.locator('#login-email').fill('navigation@example.org');
  await page.locator('#login-captcha').fill('24680');
  await page.locator('#send-code').click();
  await page.locator('#code-step:not([hidden])').waitFor({ timeout: 0 });
  const code = mail.at(-1)?.text.match(/\b\d{6}\b/u)?.[0];
  assert.ok(code, 'the disposable mail fixture captures the code');
  await page.locator('#login-code').fill(code);
  await page.locator('#verify-code').click();
  await returned(theoremTarget);
  await fit();
  await screenshot('email-return-theorem.png');
  mark(
    'email login returns to the exact theorem filters, create intent, person and fragment without creating or following anything',
  );

  const peopleTarget = '/people.html?q=Galois&field=algebra&offset=20#follow-researcher';
  await page.goto(origin + loginHref(peopleTarget), { timeout: 0 });
  await returned(peopleTarget);
  await fit();
  await screenshot('signed-in-return-people.png');
  mark('an already signed-in visitor returns to the exact mathematician directory and follow intent without a write');

  const password = 'disposable-navigation-password';
  await service.auth!.setPassword('navigation@example.org', password, undefined, true);
  await logout();
  const libraryTarget = '/library.html?type=skill&q=algebra&create=1&workbenchChat=' + chatId + '#new-asset';
  await page.goto(origin + loginHref(libraryTarget), { timeout: 0 });
  await page.locator('#password-submit:enabled').waitFor({ state: 'attached', timeout: 0 });
  await page.locator('#use-password').click();
  await page.locator('#password-email').fill('navigation@example.org');
  await page.locator('#login-password').fill(password);
  await page.locator('#password-submit').click();
  await returned(libraryTarget);
  await fit();
  await screenshot('password-return-library.png');
  mark('password login returns to Library filters and create intent with the original workbench conversation');

  config.auth!.termsVersion = 'navigation-v2';
  await page.goto(origin + loginHref(peopleTarget), { timeout: 0 });
  await page.locator('#terms-step:not([hidden])').waitFor({ timeout: 0 });
  await page.locator('#accept-terms').check();
  await page.locator('#confirm-terms').click();
  await returned(peopleTarget);
  mark('accepting updated terms returns to the same research page instead of discarding its filters');

  await page.goto(
    origin + '/login.html?' + new URLSearchParams({ returnTo: '//outside.example/theorems.html?create=1' }),
    { timeout: 0 },
  );
  await page.waitForURL(url => url.origin !== origin || url.pathname === '/', { timeout: 0 });
  assert.equal(new URL(page.url()).origin, origin);
  assert.equal(new URL(page.url()).pathname, '/');
  mark('an external or malformed login return falls back to the same-site workbench');

  await page.goto(origin + '/login.html?' + new URLSearchParams({ chat: chatId }), { timeout: 0 });
  await page.waitForURL(url => url.pathname === '/' && url.searchParams.get('chat') === chatId, { timeout: 0 });
  await page
    .locator('#research-chat-thread')
    .getByText(conversation.messages[0]!.text, { exact: true })
    .waitFor({ timeout: 0 });
  mark('legacy chat login links continue to return to their existing conversation');

  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 1000 });
    await page.goto(`${origin}/?chat=${chatId}`, { timeout: 0 });
    await page
      .locator('#research-chat-thread')
      .getByText(conversation.messages[0]!.text, { exact: true })
      .waitFor({ timeout: 0 });
    const draft = `${width}px: retain this unsent draft across the shared navigation`;
    await page.locator('#formalize-original').fill(draft);
    for (const destination of ['workspace', 'theorems', 'people', 'library'] as const) {
      const nav = await navigation();
      assert.deepEqual(await nav.locator('a:not(#open-classics)').allTextContents(), labels.slice(1));
      assert.equal(
        new URL((await page.locator('#workbench-home').getAttribute('href')) ?? '', origin).searchParams.get('chat'),
        chatId,
      );
      const links = await nav
        .locator('a:not(#open-classics)')
        .evaluateAll(nodes => nodes.map(node => ({ text: node.textContent, href: (node as HTMLAnchorElement).href })));
      for (const link of links) {
        const url = new URL(link.href);
        assert.equal(url.origin, origin);
        assert.equal(url.searchParams.get(link.text === '工作台' ? 'chat' : 'workbenchChat'), chatId);
      }
      if (destination === 'theorems') {
        await fit();
        await screenshot(`workbench-navigation-${width}.png`);
      }
      await nav.locator(`a[href^="${destination}.html"]`).click();
      await page.waitForURL(
        url => url.pathname === `/${destination}.html` && url.searchParams.get('workbenchChat') === chatId,
        { timeout: 0 },
      );
      const shared = page.locator('.research-nav');
      await shared.waitFor({ timeout: 0 });
      const currentLabel = { workspace: '我的研究', theorems: '定理', people: '数学家', library: '数学库' }[
        destination
      ];
      assert.equal(await page.locator('[data-navigation-current]').innerText(), currentLabel);
      const otherPages = await navigation();
      assert.deepEqual(await otherPages.locator('a').allTextContents(), [
        ...labels.slice(1).filter(label => label !== currentLabel),
        '帮助',
      ]);
      for (const link of [
        ...(await shared
          .locator('a')
          .evaluateAll(nodes =>
            nodes.map(node => ({ text: node.textContent, href: (node as HTMLAnchorElement).href })),
          )),
        ...(await otherPages
          .locator('a')
          .evaluateAll(nodes =>
            nodes.map(node => ({ text: node.textContent, href: (node as HTMLAnchorElement).href })),
          )),
      ]) {
        const url = new URL(link.href);
        assert.equal(url.searchParams.get(link.text === '工作台' ? 'chat' : 'workbenchChat'), chatId);
      }
      await fit();
      await screenshot(`${destination}-navigation-${width}.png`, false);
      await shared.getByRole('link', { name: '工作台', exact: true }).click();
      await page.waitForURL(url => url.pathname === '/' && url.searchParams.get('chat') === chatId, { timeout: 0 });
      await page
        .locator('#research-chat-thread')
        .getByText(conversation.messages[0]!.text, { exact: true })
        .waitFor({ timeout: 0 });
      assert.equal(await page.locator('#formalize-original').inputValue(), draft);
    }
    mark(
      `${width}px: all four destinations are reachable and each research page returns to the original conversation and unsent draft`,
    );
  }

  const sourceRun = crypto.randomUUID();
  const assertContext = (address = page.url()) => {
    const url = new URL(address, origin);
    assert.equal(url.searchParams.get('workbenchChat'), chatId);
    assert.equal(url.searchParams.get('workbenchRun'), sourceRun);
  };
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 1000 });
    await page.goto(`${origin}/people.html?workbenchChat=${chatId}&workbenchRun=${sourceRun}`, { timeout: 0 });
    const search = page.getByRole('searchbox', { name: '姓名、简介或领域', exact: true });
    const field = page.getByLabel('按研究领域筛选', { exact: true });
    await search.waitFor({ timeout: 0 });
    await search.fill('Galois');
    await page.getByRole('button', { name: '搜索', exact: true }).click();
    await page.waitForFunction(() => document.querySelectorAll('.research-directory-card').length === 1, undefined, {
      timeout: 0,
    });
    assertContext();
    await search.fill('');
    await field.fill('Algebra');
    await page.waitForFunction(() => document.querySelectorAll('.research-directory-card').length === 12, undefined, {
      timeout: 0,
    });
    assert.equal(
      new URL(page.url()).searchParams.has('q'),
      false,
      'changing the field applies the visible cleared search draft',
    );
    assertContext();
    await page.getByRole('button', { name: '下一页', exact: true }).click();
    await page.waitForFunction(
      () =>
        new URL(location.href).searchParams.get('offset') === '12' &&
        document.querySelectorAll('.research-directory-card').length === 2,
      undefined,
      { timeout: 0 },
    );
    assertContext();
    await page.locator('.research-directory-card .research-card-heading a').first().click();
    await page.locator('.research-breadcrumb a').waitFor({ timeout: 0 });
    assertContext();
    assert.equal(new URL(page.url()).searchParams.get('offset'), '12');
    await page.locator('.research-breadcrumb a').click();
    await page.getByRole('button', { name: '上一页', exact: true }).waitFor({ timeout: 0 });
    assertContext();
    await search.fill('Galois');
    await page.getByRole('button', { name: '搜索', exact: true }).click();
    await page.waitForFunction(() => document.querySelectorAll('.research-directory-card').length === 1, undefined, {
      timeout: 0,
    });
    await page.getByRole('link', { name: colleague.displayName, exact: true }).click();
    await page.getByRole('heading', { level: 1, name: colleague.displayName, exact: true }).waitFor({ timeout: 0 });
    assertContext();
    await page.locator('#research-projects').getByText(colleagueProject.title, { exact: true }).click();
    await page.getByRole('heading', { level: 1, name: colleagueProject.title, exact: true }).waitFor({ timeout: 0 });
    assertContext();
    await page.getByRole('link', { name: colleague.displayName, exact: true }).first().click();
    await page.getByRole('heading', { level: 1, name: colleague.displayName, exact: true }).waitFor({ timeout: 0 });
    assertContext();
    const workbench = page.locator('.research-nav').getByRole('link', { name: '工作台', exact: true });
    assert.equal(new URL((await workbench.getAttribute('href'))!, origin).searchParams.get('chat'), chatId);
    await fit();
    await screenshot(`people-context-detail-${width}.png`, false);
    await workbench.click();
    await page.waitForURL(url => url.pathname === '/' && url.searchParams.get('chat') === chatId, { timeout: 0 });
    await page
      .locator('#research-chat-thread')
      .getByText(conversation.messages[0]!.text, { exact: true })
      .waitFor({ timeout: 0 });
    mark(
      `${width}px: cleared search draft, field filter, pagination, profile, project and author retain the original conversation and run source`,
    );
  }
  await page.goto(`${origin}/people.html?workbenchChat=${chatId}&workbenchRun=${sourceRun}`, { timeout: 0 });
  await page.getByRole('link', { name: '我的主页', exact: true }).click();
  await page.getByRole('heading', { level: 1, name: '我的主页', exact: true }).waitFor({ timeout: 0 });
  assertContext();
  await page.getByRole('link', { name: '完善我的资料', exact: true }).click();
  const profileName = page.getByLabel('显示名', { exact: true });
  await profileName.waitFor({ timeout: 0 });
  await page.waitForFunction(
    () => document.querySelector('#profile-management input') === document.activeElement,
    undefined,
    { timeout: 0 },
  );
  assert.equal(await profileName.inputValue(), '');
  assert.equal(await profileName.evaluate(element => element === document.activeElement), true);
  await screenshot('blank-profile-editor.png', false);
  mark('a first-time blank profile has a visible heading and top action that opens and focuses its editor');

  await page.goto(`${origin}/people.html?q=no-such-researcher&workbenchChat=${chatId}&workbenchRun=${sourceRun}`, {
    timeout: 0,
  });
  await page.locator('[data-people-empty]').waitFor({ timeout: 0 });
  await page.locator('[data-people-reset]').click();
  await page.waitForFunction(() => document.querySelectorAll('.research-directory-card').length === 12, undefined, {
    timeout: 0,
  });
  assert.equal(await page.getByRole('searchbox', { name: '姓名、简介或领域', exact: true }).inputValue(), '');
  assertContext();
  mark('the unmatched directory clears applied and visible filters while retaining the workbench source');

  await page.route('**/api/research/people?*', route => route.fulfill({ json: { items: [], fields: [], total: 0 } }));
  await page.goto(`${origin}/people.html?workbenchChat=${chatId}&workbenchRun=${sourceRun}`, { timeout: 0 });
  await page
    .getByText('还没有公开的数学家资料。完善并公开你的资料，让同行找到你。', { exact: true })
    .waitFor({ timeout: 0 });
  assert.equal(await page.locator('[data-people-reset]').count(), 0);
  await page.locator('[data-people-empty]').getByRole('link', { name: '完善我的资料', exact: true }).click();
  await page.getByLabel('显示名', { exact: true }).waitFor({ timeout: 0 });
  assertContext();
  await page.unroute('**/api/research/people?*');
  mark('an unfiltered empty public directory explains profile publication and opens the signed-in profile editor');

  await page.goto(`${origin}/theorems.html?id=${colleagueProject.id}&run=${crypto.randomUUID()}`, { timeout: 0 });
  await page.getByRole('heading', { level: 1, name: colleagueProject.title, exact: true }).waitFor({ timeout: 0 });
  assert.equal(
    new URL(
      (await page.locator('.research-nav').getByRole('link', { name: '工作台', exact: true }).getAttribute('href'))!,
      origin,
    ).search,
    '',
  );
  mark('a project target run is never promoted into a workbench return source');

  await page.goto(
    `${origin}/theorems.html?collection=research&create=1&workbenchChat=${chatId}&workbenchRun=${sourceRun}`,
    { timeout: 0 },
  );
  await page.getByLabel('定理名称', { exact: true }).fill('新项目的首个陈述');
  allowProjectCreate = true;
  await page.getByRole('button', { name: '创建定理', exact: true }).click();
  await page.waitForURL(
    url => url.pathname === '/theorems.html' && url.searchParams.has('id') && url.hash === '#statement-versions',
    { timeout: 0 },
  );
  allowProjectCreate = false;
  const firstStatement = page.locator('[data-project-statement-editor]');
  await firstStatement.getByLabel('自然语言 / TeX 原题', { exact: true }).waitFor({ timeout: 0 });
  await page.waitForFunction(
    () => document.querySelector('[data-project-statement-editor] textarea') === document.activeElement,
    undefined,
    { timeout: 0 },
  );
  assert.equal(await firstStatement.evaluate((element: HTMLDetailsElement) => element.open), true);
  assertContext();
  assert.equal(
    await firstStatement
      .getByLabel('自然语言 / TeX 原题', { exact: true })
      .evaluate(element => element === document.activeElement),
    true,
  );
  await fit();
  await screenshot('created-project-first-statement.png', false);
  assert.equal(projectWrites.length, 1);
  mark(
    'creating one disposable project opens and focuses its first statement editor with the original context and starts no research',
  );

  await logout();
  const filteredPerson = `/people.html?id=${colleague.id}&q=Galois&field=Algebra&offset=12&workbenchChat=${chatId}&workbenchRun=${sourceRun}#research-contributions`;
  await page.goto(origin + filteredPerson, { timeout: 0 });
  const followLogin = page.getByRole('link', { name: '登录后关注', exact: true });
  await followLogin.waitFor({ timeout: 0 });
  assert.equal(new URL((await followLogin.getAttribute('href'))!, origin).searchParams.get('returnTo'), filteredPerson);
  await followLogin.click();
  await page.locator('#password-submit:enabled').waitFor({ state: 'attached', timeout: 0 });
  await page.locator('#use-password').click();
  await page.locator('#password-email').fill('navigation@example.org');
  await page.locator('#accept-terms').check();
  await page.locator('#login-password').fill(password);
  await page.locator('#password-submit').click();
  await returned(filteredPerson);
  assertContext();
  const follow = page.getByRole('button', { name: '关注', exact: true });
  await follow.waitFor({ timeout: 0 });
  assert.equal(await follow.getAttribute('aria-pressed'), 'false');
  await fit();
  await screenshot('filtered-profile-login-return.png', false);
  mark(
    'the real profile sign-in retains filters, contribution fragment and original conversation/run without automatically following',
  );

  await logout();
  const anonymousLibraryTarget = '/library.html?type=skill&q=radicals&workbenchChat=' + chatId + '&tag=algebra';
  await page.goto(origin + anonymousLibraryTarget, { timeout: 0 });
  const createAsset = page.getByRole('link', { name: '登录后创建成果', exact: true });
  await createAsset.waitFor({ timeout: 0 });
  const expectedCreate = new URL(anonymousLibraryTarget, origin);
  expectedCreate.searchParams.set('create', '1');
  expectedCreate.hash = 'new-asset';
  const createLogin = new URL((await createAsset.getAttribute('href')) ?? '', page.url());
  assert.equal(createLogin.pathname, '/login.html');
  assert.equal(
    createLogin.searchParams.get('returnTo'),
    expectedCreate.pathname + expectedCreate.search + expectedCreate.hash,
  );
  await createAsset.click();
  await page.locator('#password-submit:enabled').waitFor({ state: 'attached', timeout: 0 });
  await screenshot('library-anonymous-create-login.png', false);
  await page.locator('#use-password').click();
  await page.locator('#password-email').fill('navigation@example.org');
  await page.locator('#accept-terms').check();
  await page.locator('#login-password').fill(password);
  await page.locator('#password-submit').click();
  await returned(expectedCreate.pathname + expectedCreate.search + expectedCreate.hash);
  await page.locator('#new-asset').waitFor({ timeout: 0 });
  await fit();
  await screenshot('library-create-intent-return.png', false);
  mark(
    'the real anonymous Library create link preserves all filters and chat, then opens the creation panel after login without creating an asset',
  );
  assert.deepEqual(writes, []);
  assert.deepEqual(external, []);
  assert.deepEqual(forbiddenCalls, []);
  assert.deepEqual(errors, []);
} catch (error) {
  failure = error;
  await page.screenshot({ path: path.join(output, 'failure.png'), fullPage: true, timeout: 0 }).catch(() => undefined);
  throw error;
} finally {
  await browser.close();
  await service.close();
  await fs.rm(temporary, { recursive: true, force: true });
  await fs.writeFile(
    path.join(output, 'report.json'),
    JSON.stringify(
      {
        status: failure ? 'failed' : 'passed',
        checkedAt: new Date().toISOString(),
        checks,
        screenshots,
        browserTimeouts: 0,
        deadline: null,
        tokenLimit: null,
        roundLimit: null,
        realModelCalls: 0,
        realLeanProcesses: 0,
        externalMail: false,
        fixturesRemoved: true,
        errors,
        external,
        writes,
        projectWrites,
        forbiddenCalls,
        ...(failure ? { error: failure instanceof Error ? failure.stack : String(failure) } : {}),
      },
      null,
      2,
    ) + '\n',
  );
}
