import { useEffect, useRef, useState } from 'preact/hooks';
import type { ResearchBookmarkTarget } from '../researchCollectionTypes';
import { workbenchReturn } from '../shared';
import { locale } from '../i18n';
import { CollaborationInbox } from './collaborationInbox';
import { BookmarkControl, CollectionsPanel } from './researchCollections';
import { AssetUpdatesPanel } from './researchReleaseComparison';
import { WorkspaceSearch } from './workspaceSearch';
import { WorkspaceRecordsView } from './workspaceRecords';
import { WorkspaceUsage } from './workspaceUsage';
import { PersonalDraftsPanel } from './researchPersonal';
import { LibraryTrialHistory } from './researchLibraryTrialHistory';
import { ProductStatusPanel } from './productStatus';
import { Empty, nameOf, Panel, tx, type ResearchContext } from './researchShared';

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
            <WorkspaceRecordsView context={context} />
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
