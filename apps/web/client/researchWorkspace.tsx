import { statementConfirmation } from '../presentation';
import { useEffect, useRef, useState } from 'preact/hooks';
import type { ResearchBrief, ResearchUsageLedger } from '../researchWorkspaceTypes';
import type { ResearchBookmarkTarget } from '../researchCollectionTypes';
import { workbenchReturn } from '../shared';
import { locale } from '../i18n';
import { formatTokens } from '../presentation';
import { Rich, RichProse } from './richText';
import { CollaborationInbox } from './collaborationInbox';
import { BookmarkControl, CollectionsPanel } from './researchCollections';
import { AssetUpdatesPanel } from './researchReleaseComparison';
import { downloadResearchFile, researchBriefMarkdown } from './researchBriefExport';
import { loadMath } from './mathAssets';
import { briefFontUsage, embedBriefFonts } from './researchBriefFonts';
import { WorkspaceSearch } from './workspaceSearch';
import { WorkspaceUsage } from './workspaceUsage';
import { PersonalDraftsPanel } from './researchPersonal';
import { LibraryTrialHistory } from './researchLibraryTrialHistory';
import { ProductStatusPanel } from './productStatus';
import {
  base,
  enc,
  Empty,
  ErrorBox,
  nameOf,
  Panel,
  State,
  stamp,
  tx,
  useResource,
  type Item,
  type ResearchContext,
} from './researchShared';

const tabs = {
  inbox: tx('我的待办', 'My inbox'),
  search: tx('全局搜索', 'Search'),
  usage: tx('用量账本', 'Usage'),
  brief: tx('研究简报', 'Research briefs'),
  collections: tx('专题资料夹', 'Collections'),
  drafts: tx('账号草稿', 'Account drafts'),
  trials: tx('数学库试用', 'Library trials'),
  help: tx('帮助与版本', 'Help and version'),
} as const;
type Tab = keyof typeof tabs;
const primaryTabs: Tab[] = ['inbox', 'search', 'brief', 'collections'];
const readTab = (): Tab => {
  const value = new URLSearchParams(location.search).get('tab') ?? '';
  return value in tabs ? (value as Tab) : 'inbox';
};
export function WorkspacePage({ context }: { context: ResearchContext }) {
  const [tab, setTab] = useState<Tab>(readTab);
  const navigation = useRef<HTMLElement>(null);
  useEffect(() => {
    const back = () => setTab(readTab());
    window.addEventListener('popstate', back);
    return () => window.removeEventListener('popstate', back);
  }, []);
  useEffect(() => {
    const nav = navigation.current,
      selected = nav?.querySelector<HTMLElement>('[aria-current="page"]');
    if (!nav || !selected) return;
    const bounds = nav.getBoundingClientRect(),
      current = selected.getBoundingClientRect();
    if (current.left < bounds.left) nav.scrollLeft += current.left - bounds.left;
    else if (current.right > bounds.right) nav.scrollLeft += current.right - bounds.right;
  }, [tab]);
  useEffect(() => {
    if (location.hash === '#asset-updates')
      requestAnimationFrame(() => document.getElementById('asset-updates')?.scrollIntoView({ block: 'start' }));
  }, [tab]);
  const choose = (next: Tab) => {
    const url = new URL(location.href);
    url.searchParams.set('tab', next);
    url.hash = '';
    history.pushState(null, '', url);
    setTab(next);
  };
  const loginParameters = new URLSearchParams(location.search);
  loginParameters.set('returnTo', 'workspace');
  loginParameters.set('tab', tab);
  loginParameters.set('lang', locale);
  return (
    <div class="workspace-page" data-workspace-page>
      <header class="workspace-heading">
        <div>
          <p class="research-eyebrow">TheoremOS / Research</p>
          <h1>{tx('我的研究', 'My research')}</h1>
          <p>
            {tx(
              '接着处理待办，找回线索，整理研究结果。',
              'Pick up a task, find a lead, or bring your research together.',
            )}
          </p>
        </div>
        <div class="research-actions">
          <a class="button" href={`practice.html?lang=${locale}`}>
            {tx('参与演练', 'Try the practice')}
          </a>
          <a class="button button-primary" href="./">
            {tx('开始研究', 'Start research')}
          </a>
        </div>
      </header>
      <div class="workspace-tabbar">
        <nav ref={navigation} class="workspace-tabs" aria-label={tx('个人研究工具', 'Personal research tools')}>
          {(Object.keys(tabs) as Tab[])
            .filter(id => primaryTabs.includes(id) || id === tab)
            .map(id => (
              <a
                key={id}
                href={`workspace.html?tab=${id}`}
                aria-current={tab === id ? 'page' : undefined}
                onClick={event => {
                  if (event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
                  event.preventDefault();
                  choose(id);
                }}
              >
                {tabs[id]}
              </a>
            ))}
        </nav>
        <details class="workspace-tabs-more">
          <summary>{tx('更多页面', 'More pages')}</summary>
          <div>
            {(Object.keys(tabs) as Tab[])
              .filter(id => !primaryTabs.includes(id) && id !== tab)
              .map(id => (
                <a
                  key={id}
                  href={`workspace.html?tab=${id}`}
                  onClick={event => {
                    if (event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
                    event.preventDefault();
                    event.currentTarget.closest('details')!.open = false;
                    choose(id);
                  }}
                >
                  {tabs[id]}
                </a>
              ))}
          </div>
        </details>
      </div>
      {tab === 'help' ? (
        <ProductStatusPanel />
      ) : !context.session.authenticated ? (
        <Panel title={tx('登录后继续你的研究', 'Sign in to continue your research')}>
          <p>
            {tx(
              '待办、搜索、用量和资料夹保存在你的账号中。',
              'Your inbox, search, usage and collections belong to your account.',
            )}
          </p>
          <div class="research-actions">
            <a class="button button-primary" href={`login.html${workbenchReturn(loginParameters.toString())}`}>
              {tx('登录', 'Sign in')}
            </a>
            <a href={`practice.html?lang=${locale}`}>
              {tx('先体验一次完整参与流程', 'Try the participation flow first')}
            </a>
          </div>
        </Panel>
      ) : (
        <div class="workspace-content" key={tab}>
          {tab === 'inbox' ? (
            <>
              <CollaborationInbox
                context={context}
                heading={false}
                emptyState={
                  <Empty>
                    {tx('暂无待办', 'No to-dos yet')} ·{' '}
                    <a class="text-button" href={`workspace.html?tab=search&lang=${locale}`}>
                      {tx('查找已有研究', 'Find existing research')}
                    </a>
                  </Empty>
                }
              />
              <AssetUpdatesPanel context={context} />
            </>
          ) : tab === 'search' ? (
            <WorkspaceSearch context={context} />
          ) : tab === 'usage' ? (
            <WorkspaceUsage context={context} />
          ) : tab === 'brief' ? (
            <WorkspaceBrief context={context} />
          ) : tab === 'drafts' ? (
            <PersonalDraftsPanel context={context} />
          ) : tab === 'trials' ? (
            <LibraryTrialHistory context={context} />
          ) : (
            <>
              <SaveIncomingTarget context={context} />
              <CollectionsPanel context={context} />
            </>
          )}
        </div>
      )}
    </div>
  );
}
function SaveIncomingTarget({ context }: { context: ResearchContext }) {
  const parameters = new URLSearchParams(location.search),
    runId = parameters.get('saveRun');
  if (!runId) return null;
  const taskId = parameters.get('task'),
    taskVersion = parameters.get('taskVersion'),
    commit = parameters.get('commit');
  const projectId = parameters.get('project') ?? undefined;
  const target: ResearchBookmarkTarget =
    taskId && taskVersion && commit
      ? { kind: 'task', runId, taskId, taskVersion, commit, ...(projectId ? { projectId } : {}) }
      : { kind: 'run', runId, ...(projectId ? { projectId } : {}) };
  return (
    <Panel title={tx('保存这份研究材料', 'Save this research material')}>
      <p>{taskId ?? runId}</p>
      <BookmarkControl context={context} target={target} />
    </Panel>
  );
}

export const evidenceStatus = (status: string) =>
  (
    ({
      accepted: tx('验收通过', 'Accepted'),
      confirmed: tx('已确认', 'Confirmed'),
      approved: tx('审核通过', 'Approved'),
      checked: tx('检查通过', 'Checked'),
      applied: tx('已应用', 'Applied'),
      recorded: tx('已记录', 'Recorded'),
      goal: tx('原题目标', 'Original goal'),
      lemma: tx('辅助引理', 'Helper lemma'),
      research: tx('研究任务', 'Research task'),
      sketch: tx('证明思路', 'Proof sketch'),
      evaluated_passed: tx('完整原题验收通过', 'Full problem accepted'),
      limit_reached: tx('达到预算后结束', 'Stopped at the budget limit'),
      evaluated_failed: tx('验收未通过', 'Acceptance failed'),
      evaluated_rejected: tx('验收未通过', 'Acceptance failed'),
    }) as Record<string, string>
  )[status] ?? nameOf(status);
function EvidenceState({ value }: { value: string }) {
  return (
    <span class="research-state" data-state={value}>
      {evidenceStatus(value)}
    </span>
  );
}
function WorkspaceBrief({ context }: { context: ResearchContext }) {
  const params = new URLSearchParams(location.search),
    [selected, setSelected] = useState(params.get('run') ?? ''),
    [projectId, setProjectId] = useState(params.get('project') ?? '');
  const ledger = useResource<ResearchUsageLedger>(`${base}/workspace/usage`);
  const options =
    ledger.data?.groups.flatMap(group =>
      group.entries.filter(entry => entry.stage === 'proof').map(entry => ({ entry, group })),
    ) ?? [];
  const data = useResource<Item<ResearchBrief>>(
    selected ? `${base}/workspace/brief/${enc(selected)}${projectId ? `?project=${enc(projectId)}` : ''}` : undefined,
  );
  const choose = (runId: string) => {
    const href = options.find(option => option.entry.id === `proof:${runId}`)?.entry.href;
    const project = href?.startsWith('theorems.html')
      ? (new URL(href, location.href).searchParams.get('id') ?? '')
      : '';
    setSelected(runId);
    setProjectId(project);
    const url = new URL(location.href);
    url.searchParams.set('run', runId);
    if (project) url.searchParams.set('project', project);
    else url.searchParams.delete('project');
    history.replaceState(null, '', url);
  };
  return (
    <>
      <Panel
        title={tx('研究简报', 'Research briefs')}
        note={tx(
          '把问题、历次尝试、证明路线和人工决定整理成一份可交付的记录。',
          'Bring the problem, attempts, proof route and human decisions into one deliverable.',
        )}
      >
        <ErrorBox message={ledger.error} />
        {ledger.error && (
          <button class="button" type="button" onClick={ledger.refresh}>
            {tx('重新读取', 'Try again')}
          </button>
        )}
        {options.length > 0 && (
          <label class="workspace-select">
            {tx('选择研究记录', 'Choose a research run')}
            <select value={selected} onChange={event => choose(event.currentTarget.value)}>
              <option value="">{tx('选择一次研究…', 'Choose a run…')}</option>
              {options.map(({ entry }) => (
                <option key={entry.id} value={entry.id.slice(6)}>
                  {entry.title} · {evidenceStatus(entry.status)} · {stamp(entry.startedAt)}
                </option>
              ))}
            </select>
          </label>
        )}
        {!ledger.loading && !options.length && !selected && (
          <Empty>
            {tx(
              '你自己的或项目中的研究记录会显示在这里。',
              'Your own and your projects’ research records will appear here.',
            )}
          </Empty>
        )}
        {!selected && options.length > 0 && (
          <Empty>{tx('选择一次研究，即可预览和导出简报。', 'Choose a run to preview and export its brief.')}</Empty>
        )}
        {data.loading && <p role="status">{tx('正在整理研究记录…', 'Preparing the brief…')}</p>}
        <ErrorBox message={data.error} />
        {data.error && (
          <button class="button" type="button" onClick={data.refresh}>
            {tx('重新读取', 'Try again')}
          </button>
        )}
      </Panel>
      {data.data && <BriefPreview brief={data.data.item} context={context} />}
    </>
  );
}

export function BriefPreview({ brief, context }: { brief: ResearchBrief; context: ResearchContext }) {
  const article = useRef<HTMLElement>(null),
    [error, setError] = useState(''),
    [exporting, setExporting] = useState(false);
  const exportHtml = async () => {
    const source = article.current;
    if (exporting || !source) return;
    setExporting(true);
    setError('');
    try {
      // Keep this download tied to the clicked brief even if its preview is replaced while assets load.
      const copy = source.cloneNode(true) as HTMLElement,
        width = source.getBoundingClientRect().width;
      const sourceURL = location.href,
        title = brief.title,
        runId = brief.selectedRunId,
        language = locale;
      copy
        .querySelectorAll('[data-brief-controls],details.research-bookmark-control,.research-error')
        .forEach(element => element.remove());
      copy.querySelectorAll('details').forEach(details => (details.open = true));
      copy.querySelectorAll<HTMLAnchorElement>('a[href]').forEach(anchor => {
        const href = anchor.getAttribute('href')!;
        if (!href.startsWith('#')) anchor.href = new URL(href, sourceURL).href;
      });
      const math = await loadMath();
      // The clone has no live MathFormula effects, so finish formulas captured before the runtime was ready.
      copy.querySelectorAll<HTMLElement>('.math:not([data-math-state="ready"])').forEach(element => {
        const formula = element.title,
          fallback = element.textContent ?? '',
          suffix = fallback.startsWith(formula) ? fallback.slice(formula.length) : '';
        try {
          math.render(formula, element, {
            displayMode: element.classList.contains('math-display'),
            throwOnError: true,
            trust: false,
            strict: 'ignore',
            maxSize: 20,
            maxExpand: 1000,
            output: 'htmlAndMathml',
          });
          if (suffix) {
            const bases = element.querySelectorAll('.katex-html > .katex-base');
            (bases.item(bases.length - 1) ?? element).append(suffix);
          }
          element.classList.remove('math-source');
          element.dataset.mathState = 'ready';
        } catch {
          element.textContent = fallback;
          element.dataset.mathState = 'source';
        }
      });
      const sheets = await Promise.all(
        ['app.css', 'research.css', 'assets/katex/katex.min.css'].map(async href => {
          const url = new URL(href, sourceURL).href,
            response = await fetch(url);
          if (!response.ok)
            throw new Error(tx('导出样式未能读取，请重试。', 'Export styles could not be loaded. Please retry.'));
          return { css: await response.text(), url };
        }),
      );
      const preview = document.createElement('div');
      preview.className = 'research-page';
      preview.setAttribute('aria-hidden', 'true');
      Object.assign(preview.style, {
        position: 'fixed',
        left: '-10000px',
        top: '0',
        width: `${width}px`,
        pointerEvents: 'none',
      });
      preview.append(copy);
      document.body.append(preview);
      let embedded: string[];
      try {
        embedded = await embedBriefFonts(sheets, briefFontUsage(copy), async url => {
          const response = await fetch(url);
          if (!response.ok)
            throw new Error(tx('导出字体未能读取，请重试。', 'Export fonts could not be loaded. Please retry.'));
          const blob = await response.blob();
          return await new Promise<string>((resolve, reject) => {
            const reader = new FileReader();
            reader.onload = () => resolve(String(reader.result));
            reader.onerror = () => reject(reader.error);
            reader.readAsDataURL(new Blob([blob], { type: 'font/woff2' }));
          });
        });
      } finally {
        preview.remove();
      }
      const documentCopy = document.implementation.createHTMLDocument(title);
      documentCopy.documentElement.lang = language === 'en' ? 'en' : 'zh-CN';
      const charset = documentCopy.createElement('meta');
      charset.setAttribute('charset', 'utf-8');
      documentCopy.head.prepend(charset);
      const meta = documentCopy.createElement('meta');
      meta.name = 'viewport';
      meta.content = 'width=device-width, initial-scale=1';
      documentCopy.head.append(meta);
      const style = documentCopy.createElement('style');
      style.textContent =
        embedded.join('\n') +
        '\nbody{display:block;margin:0;padding:40px;background:#fff;color:#222}.workspace-brief{max-width:920px;margin:auto}.topbar{display:none}@media(max-width:700px){body{padding:16px}}@media print{body{padding:0}}';
      documentCopy.head.append(style);
      documentCopy.body.className = 'research-page';
      documentCopy.body.append(documentCopy.importNode(copy, true));
      downloadResearchFile(
        `theoremos-brief-${runId}.html`,
        `<!doctype html>\n${documentCopy.documentElement.outerHTML}`,
        'text/html;charset=utf-8',
      );
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setExporting(false);
    }
  };
  const taskName = (id: string) => brief.tasks.find(task => task.id === id)?.title ?? id;
  const acceptanceLabel =
    brief.accepted && brief.formalization
      ? ['pending', 'rejected', 'interrupted', 'superseded'].includes(brief.formalization.confirmation ?? '')
        ? tx('候选 Lean 陈述证明通过', 'Candidate Lean statement accepted')
        : tx('Lean 陈述证明通过', 'Lean statement accepted')
      : brief.accepted
        ? tx('完整原题验收通过', 'Full problem accepted')
        : evidenceStatus(brief.acceptance.status);
  return (
    <article ref={article} class="workspace-brief" data-research-brief>
      <div class="workspace-brief-controls research-actions" data-brief-controls>
        <button
          class="button"
          type="button"
          onClick={() =>
            downloadResearchFile(
              `theoremos-brief-${brief.selectedRunId}.md`,
              researchBriefMarkdown(brief, locale, location.origin),
              'text/markdown;charset=utf-8',
            )
          }
        >
          Markdown
        </button>
        <button class="button" type="button" onClick={() => void exportHtml()} disabled={exporting}>
          {exporting ? tx('正在导出…', 'Exporting…') : 'HTML'}
        </button>
        <button class="button" type="button" onClick={() => window.print()}>
          {tx('打印 / 存为 PDF', 'Print / Save as PDF')}
        </button>
        <a href={brief.runHref}>{tx('回到研究', 'Open research')}</a>
        <a
          href={`problem.html?${new URLSearchParams({ run: brief.selectedRunId, ...(new URL(brief.runHref, location.href).searchParams.get('id') ? { project: new URL(brief.runHref, location.href).searchParams.get('id')! } : {}) })}`}
        >
          {tx('题目工作区', 'Problem workspace')}
        </a>
        <BookmarkControl
          context={context}
          target={{
            kind: 'run',
            runId: brief.selectedRunId,
            ...(new URL(brief.runHref, location.href).searchParams.get('id')
              ? { projectId: new URL(brief.runHref, location.href).searchParams.get('id')! }
              : {}),
          }}
        />
      </div>
      <ErrorBox message={error} />
      <header class="workspace-brief-heading">
        <p class="research-eyebrow">TheoremOS · {tx('研究简报', 'Research brief')}</p>
        <h2>
          <Rich text={brief.title} />
        </h2>
        <p>
          {stamp(brief.generatedAt)} · {brief.environment}
        </p>
        <span class="research-state" data-state={brief.accepted ? 'accepted' : 'pending'}>
          {brief.accepted ? acceptanceLabel : tx('尚未通过完整原题验收', 'Full problem not accepted')}
        </span>
      </header>
      <section>
        <h3>{tx('问题', 'Problem')}</h3>
        <RichProse text={brief.statement} />
        <details>
          <summary>{tx('冻结的 Lean 陈述', 'Frozen Lean statement')}</summary>
          <pre>
            <code>{brief.leanStatement}</code>
          </pre>
        </details>
        {brief.formalization && (
          <p>{statementConfirmation(brief.formalization.confirmation, false, brief.formalization.reviewMode)}</p>
        )}
        <details>
          <summary>{tx('冻结身份', 'Frozen identities')}</summary>
          <dl>
            <dt>{tx('原题源码摘要', 'Original source digest')}</dt>
            <dd>
              <code>{brief.sourceDigest}</code>
            </dd>
            {brief.environmentDigest && (
              <>
                <dt>{tx('环境摘要', 'Environment digest')}</dt>
                <dd>
                  <code>{brief.environmentDigest}</code>
                </dd>
              </>
            )}
            {brief.formalization?.evidenceDigest && (
              <>
                <dt>{tx('形式化证据', 'Formalization evidence')}</dt>
                <dd>
                  <code>{brief.formalization.evidenceDigest}</code>
                </dd>
              </>
            )}
          </dl>
        </details>
      </section>
      {brief.attempts.length > 0 && (
        <section>
          <h3>{tx('历次尝试', 'Research attempts')}</h3>
          <ol class="workspace-attempts">
            {brief.attempts.map(attempt => (
              <li key={attempt.id}>
                <a href={attempt.href}>
                  <Rich text={attempt.title} />
                </a>
                <span>{attempt.accepted ? tx('验收通过', 'Accepted') : evidenceStatus(attempt.status)}</span>
                <time dateTime={attempt.createdAt}>{stamp(attempt.createdAt)}</time>
                {attempt.failure && (
                  <p>
                    {tx('停止原因', 'Stop reason')}: {attempt.failure}
                  </p>
                )}
              </li>
            ))}
          </ol>
        </section>
      )}
      {(brief.routes.length > 0 || brief.tasks.length > 0) && (
        <section>
          <h3>{tx('记录的计划与尝试', 'Recorded plans and attempts')}</h3>
          {brief.routes.map(route => (
            <div key={route.id} class="workspace-route">
              <strong>{route.id}</strong>
              <p>
                {route.prerequisites.map(taskName).join(' + ') || '∅'} → {taskName(route.closingTaskId)} →{' '}
                {taskName(route.targetTaskId)}
              </p>
            </div>
          ))}
          <ol class="workspace-brief-steps">
            {brief.tasks.map(task => (
              <li key={`${task.id}:${task.version}`} id={`brief-task-${task.id}`}>
                <h4>
                  <a href={task.href}>
                    <Rich text={task.title} />
                  </a>
                </h4>
                <p class="workspace-step-state">
                  {evidenceStatus(task.kind)} · {evidenceStatus(task.proofStatus)}
                </p>
                <RichProse text={task.objective} />
                {task.statement && task.statement !== task.objective && <RichProse text={task.statement} />}
                {task.dependsOn.length > 0 && (
                  <p>
                    {tx('接在这些步骤之后', 'Depends on')}:{' '}
                    {task.dependsOn.map((id, index) => (
                      <span key={id}>
                        {index > 0 && ' · '}
                        <a href={`#brief-task-${enc(id)}`}>
                          <Rich text={taskName(id)} />
                        </a>
                      </span>
                    ))}
                  </p>
                )}
                {task.premises.length > 0 && (
                  <p>
                    {tx('前提', 'Premises')}: <Rich text={task.premises.join('; ')} />
                  </p>
                )}
                {task.derivation && (
                  <div class="workspace-derivation">
                    <h5>{tx('怎样推出', 'Derivation')}</h5>
                    <RichProse text={task.derivation} />
                  </div>
                )}
                {task.finding && (
                  <>
                    <h5>{tx('研究结论', 'Finding')}</h5>
                    <RichProse text={task.finding} />
                  </>
                )}
                {task.feedback && (
                  <>
                    <h5>{tx('反馈', 'Feedback')}</h5>
                    <RichProse text={task.feedback} />
                  </>
                )}
                <details>
                  <summary>
                    {tx('版本与检查', 'Version and checks')} · {task.checks.length}
                  </summary>
                  <code>{task.version}</code>
                  {task.commit && (
                    <p>
                      <code>{task.commit}</code>
                    </p>
                  )}
                  {task.checks.map(check => (
                    <p key={check.id}>
                      {check.passed
                        ? tx('任务检查通过', 'Task check passed')
                        : tx('任务检查未通过', 'Task check failed')}{' '}
                      · <code>{check.id}</code>
                    </p>
                  ))}
                </details>
              </li>
            ))}
          </ol>
        </section>
      )}
      {brief.decisions.length > 0 && (
        <section>
          <h3>{tx('人工决定与处理', 'Human decisions and responses')}</h3>
          {brief.decisions.map(decision => (
            <div class="workspace-decision" key={decision.id}>
              <RichProse
                text={
                  decision.kind === 'plan-edit'
                    ? tx('计划修改', 'Plan edit')
                    : decision.kind === 'plan-approval'
                      ? tx('批准研究计划', 'Plan approval')
                      : decision.text
                }
              />
              <p>
                {tx('投递', 'Delivery')}: <EvidenceState value={decision.delivery} /> · {tx('决定', 'Decision')}:{' '}
                <EvidenceState value={decision.decision} />
                {decision.execution && (
                  <>
                    {' '}
                    · {tx('执行', 'Execution')}: <State value={decision.execution} />
                  </>
                )}
              </p>
              {decision.reason && <RichProse text={decision.reason} />}
              {decision.evidenceRefs.length > 0 && (
                <details>
                  <summary>{tx('依据', 'Evidence')}</summary>
                  {decision.evidenceRefs.map(ref => (
                    <p key={ref}>
                      <code>{ref}</code>
                    </p>
                  ))}
                </details>
              )}
            </div>
          ))}
        </section>
      )}
      <section>
        <h3>{tx('独立验收', 'Independent acceptance')}</h3>
        <p>{acceptanceLabel}</p>
        <p>
          {tx('任务检查与完整原题的验收分别记录。', 'Task checks and full problem acceptance are recorded separately.')}
        </p>
        {brief.acceptance.checks.length > 0 && (
          <details>
            <summary>
              {tx('全部任务检查', 'All task checks')} · {brief.acceptance.checks.length}
            </summary>
            {brief.acceptance.checks.map(check => (
              <p key={check.id}>
                <code>{check.taskId}</code> · {check.passed ? tx('通过', 'Passed') : tx('未通过', 'Failed')} ·{' '}
                <code>{check.id}</code>
              </p>
            ))}
          </details>
        )}
      </section>
      <section>
        <h3>{tx('用量与成果', 'Usage and outcomes')}</h3>
        <p>
          {formatTokens(brief.usage.knownTokens)} {tx('已记录 Token', 'recorded tokens')} · {brief.usage.missingEntries}{' '}
          {tx('条记录缺少用量', 'records without usage')}
        </p>
        {brief.outcomes.map(outcome => (
          <p key={outcome.href}>
            <a href={outcome.href}>
              <Rich text={outcome.title} />
            </a>
            <br />
            <code>{outcome.detail}</code>
          </p>
        ))}
      </section>
    </article>
  );
}
