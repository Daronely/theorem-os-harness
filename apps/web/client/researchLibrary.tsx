import { useEffect, useRef, useState } from 'preact/hooks';
import type {
  ResearchAsset,
  ResearchAssetRelease,
  ResearchAssetKind,
  ResearchPublication,
  ResearchReleaseRef,
} from '../researchAssetTypes';
import type { ResearcherProfile } from '../researchProjectTypes';
import type { ResearchLibraryDiscovery } from '../researchLibraryDiscoveryTypes';
import { AssetEditor } from './researchAssetEditor';
import { MathDraft } from './researchLibraryDraft';
import { BookmarkControl } from './researchCollections';
import { AssetFollowControl } from './researchAssetFollow';
import { ReleaseComparison } from './researchReleaseComparison';
import { LibraryTrial } from './researchLibraryTrial';
import { LibrarySelection } from './researchLibrarySelection';
import { ReleaseContent } from './researchLibraryRelease';
import { Publish, Withdraw } from './researchLibraryPublication';
import { InstalledLibraryDirectory, InstalledLibraryModule } from './researchInstalledLibrary';
import { LibraryDiscoveryContext } from './researchLibraryDiscovery';
import { discoverySuggestedTerms } from './researchLibraryDiscoveryModel';
import { loadLeanSource } from './sourceText';
import { rememberLibraryEntry } from './libraryEntry';
import { researchLibraryHref } from './researchLibraryNavigation';
import { RichProse } from './richText';
import { OwnedDrafts, researchEnvironmentStorageKey, researchSelectionStorageKey, webDraftOwner } from './ownedDrafts';
import { loginHref, type WebEnvironment } from '../shared';
import { locale } from '../i18n';
import {
  api,
  base,
  enc,
  Empty,
  ErrorBox,
  errorText,
  Field,
  MutationState,
  nameOf,
  Panel,
  personHref,
  Search,
  stamp,
  State,
  tx,
  useMutation,
  useResource,
  type Item,
  type Items,
  type ResearchContext,
} from './researchShared';

const selectionDrafts = new OwnedDrafts(() => sessionStorage);
const libraryFilterDrafts = new OwnedDrafts(() => sessionStorage);
function rememberedSelection(): ResearchReleaseRef[] {
  try {
    const value: unknown = JSON.parse(selectionDrafts.getItem(researchSelectionStorageKey) ?? '[]');
    return Array.isArray(value)
      ? value.filter((item): item is ResearchReleaseRef =>
          Boolean(
            item && typeof item === 'object' && typeof item.assetId === 'string' && typeof item.version === 'string',
          ),
        )
      : [];
  } catch {
    return [];
  }
}
function saveSelection(value: ResearchReleaseRef[], environment?: WebEnvironment) {
  try {
    selectionDrafts.setItem(
      researchSelectionStorageKey,
      JSON.stringify(value.map(({ assetId, version }) => ({ assetId, version }))),
    );
    if (environment) selectionDrafts.setItem(researchEnvironmentStorageKey, environment);
    else selectionDrafts.removeItem(researchEnvironmentStorageKey);
    return true;
  } catch {
    return false;
  }
}

type MathematicsCollection = 'lean' | 'shared';
type LibraryView = {
  type: ResearchAssetKind;
  collection: MathematicsCollection;
  mine: boolean;
  query: string;
  area: string;
  author: string;
  environment: string;
  offset: number;
};
const viewKey = (view: Pick<LibraryView, 'type' | 'collection' | 'mine'>) =>
  view.type === 'mathematics' && view.collection === 'lean'
    ? 'mathematics:lean'
    : `${view.type}:shared:${view.mine ? 'mine' : 'browse'}`;
function rememberedLibraryView(key: string, owner: string): LibraryView | undefined {
  try {
    const value: unknown = JSON.parse(
      libraryFilterDrafts.getItem(`theoremos.research.library.filters.${key}`) ?? 'null',
    );
    if (!value || typeof value !== 'object') return;
    const saved = value as { owner?: unknown; view?: LibraryView };
    if (saved.owner !== owner || !saved.view) return;
    const view = saved.view;
    if (
      !['mathematics', 'agent', 'skill'].includes(view.type) ||
      !['lean', 'shared'].includes(view.collection) ||
      typeof view.mine !== 'boolean' ||
      !['query', 'area', 'author', 'environment'].every(
        field => typeof view[field as keyof LibraryView] === 'string',
      ) ||
      !Number.isSafeInteger(view.offset) ||
      view.offset < 0
    )
      return;
    return view;
  } catch {
    return;
  }
}
function rememberLibraryView(view: LibraryView, owner: string) {
  try {
    const value = JSON.stringify({ owner, view });
    libraryFilterDrafts.setItem(`theoremos.research.library.filters.${viewKey(view)}`, value);
    libraryFilterDrafts.setItem(`theoremos.research.library.filters.type:${view.type}`, value);
  } catch {
    /* Current filters and URL navigation still work when storage is unavailable. */
  }
}
const libraryFilterKeys = [
  'q',
  'type',
  'collection',
  'area',
  'author',
  'environment',
  'mine',
  'offset',
  'workbenchChat',
  'workbenchRun',
  'workbenchEdit',
  'lang',
  'run',
  'project',
  'task',
  'taskVersion',
  'commit',
] as const;
function filteredLibraryHref(id?: string, version?: string, filters = new URLSearchParams(location.search)) {
  if (id) return researchLibraryHref({ assetId: id, ...(version ? { version } : {}) }, filters, true);
  const parameters = new URLSearchParams();
  for (const key of libraryFilterKeys) {
    const value = filters.get(key);
    if (value) parameters.set(key, value);
  }
  if (version) parameters.set('version', version);
  return `library.html${parameters.size ? `?${parameters}` : ''}`;
}
function kindDescription(kind: ResearchAssetKind) {
  return kind === 'mathematics'
    ? tx(
        '浏览可复用的 Lean 模块、数学接口与共享库。',
        'Browse reusable Lean modules, mathematical interfaces and shared libraries.',
      )
    : kind === 'agent'
      ? tx('选择一套研究配置，安排协作与研究规则。', 'Choose a research setup with coordination and research rules.')
      : tx('为研究补充特定情境下的步骤和要求。', 'Add steps and instructions for a particular research situation.');
}

export function LibraryPage({ context }: { context: ResearchContext }) {
  const filterOwner = webDraftOwner(context.web);
  selectionDrafts.bind(filterOwner);
  libraryFilterDrafts.bind(filterOwner);
  const parameters = new URLSearchParams(location.search),
    selected = parameters.get('entry') ?? '',
    fromRun = parameters.get('fromRun'),
    installedFile = parameters.get('source') === 'installed' ? (parameters.get('module') ?? '') : '',
    catalogDigest = parameters.get('catalogDigest') ?? '';
  const initialOffset = Number(parameters.get('offset') ?? 0),
    initialCollection = parameters.get('collection');
  const hasTarget = ['run', 'task', 'taskVersion', 'commit'].every(key => parameters.has(key));
  const targetParameters = new URLSearchParams();
  for (const name of ['run', 'project', 'task', 'taskVersion', 'commit'])
    if (parameters.has(name)) targetParameters.set(name, parameters.get(name)!);
  const discovery = useResource<Item<ResearchLibraryDiscovery>>(
    hasTarget && context.session.authenticated ? `${base}/library-discovery?${targetParameters}` : undefined,
  );
  const target = discovery.data?.item;
  const legacyOpenAI = initialCollection === 'openai' && !selected && !parameters.get('module');
  useEffect(() => {
    if (!legacyOpenAI) return;
    const next = new URL('theorems.html', location.href);
    next.searchParams.set('collection', 'solved');
    if (parameters.get('q')) next.searchParams.set('q', parameters.get('q')!);
    if (parameters.get('area')) next.searchParams.set('field', parameters.get('area')!);
    location.replace(next.href);
  }, [legacyOpenAI]);
  const initialType = parameters.get('type'),
    hasDirectoryType = useRef(parameters.has('type'));
  const [query, setQuery] = useState(parameters.get('q') ?? ''),
    [type, setType] = useState<ResearchAssetKind>(
      initialType === 'agent' || initialType === 'skill' ? initialType : 'mathematics',
    ),
    [area, setArea] = useState(parameters.get('area') ?? ''),
    [author, setAuthor] = useState(parameters.get('author') ?? ''),
    [environment, setEnvironment] = useState(
      parameters.get('environment') === 'all' ? '' : (parameters.get('environment') ?? (hasTarget ? 'target' : '')),
    ),
    [mine, setMine] = useState(parameters.get('mine') === '1'),
    [creating, setCreating] = useState(
      context.session.authenticated && (parameters.get('create') === '1' || fromRun !== null),
    ),
    [selection, setSelection] = useState<ResearchReleaseRef[]>(rememberedSelection),
    [storageError, setStorageError] = useState('');
  const [creatorMounted, setCreatorMounted] = useState(creating),
    [searchReset, setSearchReset] = useState(0),
    [offset, setOffset] = useState(Number.isSafeInteger(initialOffset) && initialOffset > 0 ? initialOffset : 0),
    [collection, setCollection] = useState<MathematicsCollection>(
      installedFile
        ? 'lean'
        : selected || initialCollection === 'shared' || (hasTarget && !initialCollection)
          ? 'shared'
          : 'lean',
    );
  const showingAssets = Boolean(selected) || type !== 'mathematics' || collection === 'shared',
    ownView = mine && showingAssets;
  let searchLabel: string;
  if (!showingAssets) searchLabel = tx('Lean 名称或数学主题', 'Lean name or math topic');
  else if (type === 'agent')
    searchLabel = ownView ? tx('搜索我的 Agent', 'Search my Agents') : tx('搜索 Agent', 'Search Agents');
  else if (type === 'skill')
    searchLabel = ownView ? tx('搜索我的 Skill', 'Search my Skills') : tx('搜索 Skill', 'Search Skills');
  else if (target) searchLabel = tx('筛选任一关键词；空格分隔', 'Match any keyword; separate with spaces');
  else
    searchLabel = ownView
      ? tx('搜索我的数学库', 'Search my libraries')
      : tx('搜索共享数学库', 'Search shared libraries');
  const actualEnvironment = environment === 'target' ? (target?.environment ?? '') : environment;
  const directory = useResource<Items<ResearchAsset>>(
    !legacyOpenAI && showingAssets
      ? `${base}/library?q=${enc(hasTarget && type === 'mathematics' ? '' : query)}&type=${enc(type)}&area=${enc(area)}&author=${enc(author)}${type === 'mathematics' && actualEnvironment ? `&environment=${enc(actualEnvironment)}` : ''}${mine ? '&mine=1' : ''}`
      : undefined,
  );
  const detail = useResource<Item<ResearchAsset>>(selected ? `${base}/library/${enc(selected)}` : undefined);
  useEffect(() => {
    if (!hasDirectoryType.current && detail.data) setType(detail.data.item.type);
  }, [detail.data?.item.id]);
  const filters = new URLSearchParams({ type });
  for (const key of [
    'workbenchChat',
    'workbenchRun',
    'workbenchEdit',
    'lang',
    'run',
    'project',
    'task',
    'taskVersion',
    'commit',
  ])
    if (parameters.has(key)) filters.set(key, parameters.get(key)!);
  if (type === 'mathematics') filters.set('collection', collection);
  if (query) filters.set('q', query);
  if (area) filters.set('area', area);
  if (author) filters.set('author', author);
  if (environment) filters.set('environment', environment);
  else if (hasTarget) filters.set('environment', 'all');
  if (mine) filters.set('mine', '1');
  if (offset) filters.set('offset', String(offset));
  const filterQuery = filters.toString();
  const currentView: LibraryView = { type, collection, mine, query, area, author, environment, offset };
  useEffect(() => {
    if (legacyOpenAI) return;
    const next = new URL(location.href),
      currentFilters = new URLSearchParams(filterQuery);
    for (const key of libraryFilterKeys) {
      const value = currentFilters.get(key);
      if (value) next.searchParams.set(key, value);
      else next.searchParams.delete(key);
    }
    history.replaceState(null, '', next);
    rememberLibraryView(currentView, filterOwner);
  }, [filterQuery, legacyOpenAI]);
  const search = (value: string) => {
    setQuery(value);
    setOffset(0);
    setSearchReset(current => current + 1);
  };
  const viewFor = (nextType: ResearchAssetKind, nextCollection: MathematicsCollection, nextMine: boolean) => {
    const target = { type: nextType, collection: nextCollection, mine: nextMine };
    if (viewKey(target) === viewKey(currentView)) return currentView;
    return (
      rememberedLibraryView(viewKey(target), filterOwner) ?? {
        ...target,
        query: '',
        area: '',
        author: '',
        environment: '',
        offset: 0,
      }
    );
  };
  const applyView = (view: LibraryView) => {
    if (viewKey(view) === viewKey(currentView)) return;
    rememberLibraryView(currentView, filterOwner);
    setType(view.type);
    setCollection(view.collection);
    setMine(view.mine);
    setQuery(view.query);
    setArea(view.area);
    setAuthor(view.author);
    setEnvironment(view.environment);
    setOffset(view.offset);
    setCreating(false);
    setSearchReset(value => value + 1);
  };
  const changeCollection = (value: MathematicsCollection, owned = false) => applyView(viewFor(type, value, owned));
  const typeView = (value: ResearchAssetKind) =>
    value === type
      ? currentView
      : (rememberedLibraryView(`type:${value}`, filterOwner) ??
        viewFor(value, value === 'mathematics' ? 'lean' : 'shared', false));
  const viewHref = (view: LibraryView) => {
    const next = new URLSearchParams({ type: view.type });
    if (view.type === 'mathematics') next.set('collection', view.collection);
    if (view.mine) next.set('mine', '1');
    for (const key of ['area', 'author', 'environment'] as const) if (view[key]) next.set(key, view[key]);
    if (view.query) next.set('q', view.query);
    if (view.offset) next.set('offset', String(view.offset));
    for (const key of [
      'workbenchChat',
      'workbenchRun',
      'workbenchEdit',
      'lang',
      'run',
      'project',
      'task',
      'taskVersion',
      'commit',
    ])
      if (filters.has(key)) next.set(key, filters.get(key)!);
    return filteredLibraryHref(undefined, undefined, next);
  };
  const scopeHref = (value: 'lean' | 'shared' | 'mine') => {
    return viewHref(viewFor(type, value === 'lean' ? 'lean' : 'shared', value === 'mine'));
  };
  const choose = (ref: ResearchReleaseRef) => {
    const next = selection.some(item => item.assetId === ref.assetId && item.version === ref.version)
      ? selection.filter(item => item.assetId !== ref.assetId || item.version !== ref.version)
      : [...selection.filter(item => item.assetId !== ref.assetId), ref];
    setSelection(next);
    setStorageError(
      saveSelection(next)
        ? ''
        : tx(
            '浏览器未能保存配置选择，请逐项带入工作台。',
            'The browser could not save the selection. Open each asset in the workbench individually.',
          ),
    );
  };
  const clear = () => {
    setSelection([]);
    saveSelection([]);
  };
  const createAddress = new URL(location.href);
  createAddress.searchParams.set('create', '1');
  createAddress.hash = 'new-asset';
  if (legacyOpenAI)
    return (
      <p class="research-status" role="status">
        {tx('正在打开定理页的已解决题目…', 'Opening solved problems on the theorems page…')}
      </p>
    );
  return (
    <div class={`research-library-page${installedFile ? ' research-library-module-page' : ''}`}>
      <div class="research-heading research-library-heading">
        <div>
          <span class="research-eyebrow">TheoremOS / Library</span>
          <h1>{tx('数学库', 'Library')}</h1>
          <p>{tx('查找可复用的模块、接口和研究工具。', 'Find reusable modules, interfaces and research tools.')}</p>
        </div>
        <div class="research-heading-actions">
          {context.session.authenticated ? (
            <button
              class="button button-primary"
              type="button"
              onClick={() => {
                setCreatorMounted(true);
                setCreating(value => !value);
              }}
              aria-expanded={creating}
            >
              {creating ? tx('收起创建表单', 'Close creator') : tx('创建成果 / 工具', 'Create an asset')}
            </button>
          ) : (
            <a class="button" href={loginHref(createAddress.pathname + createAddress.search + createAddress.hash)}>
              {tx('登录后创建成果', 'Sign in to create an asset')}
            </a>
          )}
        </div>
      </div>
      {target && <LibraryDiscoveryContext target={target} query={query} chooseQuery={search} />}
      {hasTarget && !context.session.authenticated && (
        <Panel title={tx('为所选步骤找引理', 'Find a lemma for the selected step')}>
          <p>
            {tx(
              '登录后读取这个步骤的目标和前提，继续寻找可用成果。',
              'Sign in to read this step’s goal and premises and continue finding useful results.',
            )}
          </p>
          <a
            class="button"
            data-library-discovery-login
            href={loginHref(location.pathname + location.search + location.hash)}
          >
            {tx('登录并回到这一步', 'Sign in and return to this step')}
          </a>
        </Panel>
      )}
      {hasTarget && context.session.authenticated && !target && (
        <Panel title={tx('正在定位研究步骤', 'Locating the research step')}>
          <ErrorBox message={discovery.error} />
          {discovery.loading && (
            <p role="status">
              {tx('正在读取目标、前提与证明环境…', 'Loading the goal, premises and proof environment…')}
            </p>
          )}
          {discovery.error && (
            <div class="research-actions">
              <button class="button" type="button" onClick={discovery.refresh}>
                {tx('重新读取这一步', 'Reload this step')}
              </button>
              <a
                class="button"
                href={`problem.html?${new URLSearchParams({ ...Object.fromEntries(targetParameters), tab: 'route' })}`}
              >
                {tx('回到题目核对', 'Return to the problem')}
              </a>
            </div>
          )}
        </Panel>
      )}
      <div class="research-library-controls">
        <nav
          class="research-section-nav research-directory-grid research-library-type-tabs"
          aria-label={tx('内容类型', 'Content type')}
        >
          {(['mathematics', 'agent', 'skill'] as const).map(value => {
            const label = value === 'mathematics' ? tx('数学库', 'Math libraries') : nameOf(value);
            return selected || installedFile ? (
              <a key={value} href={viewHref(typeView(value))} aria-current={type === value ? 'page' : undefined}>
                {label}
              </a>
            ) : (
              <button
                key={value}
                type="button"
                aria-pressed={type === value}
                onClick={() => applyView(typeView(value))}
              >
                {label}
              </button>
            );
          })}
        </nav>
        <nav
          class="research-section-nav research-library-collections"
          aria-label={
            type === 'mathematics'
              ? tx('数学内容来源', 'Mathematics collections')
              : tx('Library 入口', 'Library sections')
          }
        >
          {type === 'mathematics' ? (
            <>
              {(['lean', 'shared'] as const).map(value =>
                selected || installedFile ? (
                  <a
                    key={value}
                    data-library-collection={value}
                    href={scopeHref(value)}
                    aria-current={collection === value && !mine ? 'page' : undefined}
                  >
                    {value === 'lean' ? tx('Lean 库', 'Lean library') : tx('共享数学库', 'Shared libraries')}
                  </a>
                ) : (
                  <button
                    key={value}
                    type="button"
                    data-library-collection={value}
                    aria-pressed={collection === value && (value === 'lean' || !mine)}
                    onClick={() => changeCollection(value)}
                  >
                    {value === 'lean' ? tx('Lean 库', 'Lean library') : tx('共享数学库', 'Shared libraries')}
                  </button>
                ),
              )}
            </>
          ) : selected ? (
            <a href={scopeHref('shared')}>{tx('浏览资源', 'Browse resources')}</a>
          ) : (
            <button type="button" aria-pressed={!mine} onClick={() => changeCollection('shared')}>
              {tx('浏览资源', 'Browse resources')}
            </button>
          )}
          {selected || installedFile ? (
            <a href={scopeHref('mine')} aria-current={ownView ? 'page' : undefined}>
              {tx('我的资源', 'My resources')}
            </a>
          ) : (
            <button type="button" aria-pressed={ownView} onClick={() => changeCollection('shared', true)}>
              {tx('我的资源', 'My resources')}
            </button>
          )}
          {!creating && selection.length > 0 && (
            <a href="#research-library-selection">
              {tx('配置选择', 'Selection')} ({selection.length})
            </a>
          )}
        </nav>
        {context.session.authenticated && (
          <div class="research-library-links">
            <a class="text-button" href="workspace.html?tab=collections">
              {tx('我的资料夹', 'My collections')}
            </a>
            <a class="text-button" href="workspace.html?tab=inbox#asset-updates">
              {tx('关注更新', 'Release updates')}
            </a>
          </div>
        )}
      </div>
      {creatorMounted && (
        <div hidden={!creating} class="research-page-section">
          <Panel
            id="new-asset"
            title={tx('创建草稿', 'Create a draft')}
            note={tx(
              '先保存到个人空间；确认内容、许可证与可见范围后再发布。',
              'Save it in your space, then review the content, license and visibility before publishing.',
            )}
          >
            {fromRun !== null ? (
              <RunAssetCreator
                runId={fromRun}
                parameters={parameters}
                onSaved={(asset, newerInput) => {
                  directory.refresh();
                  if (!newerInput) location.assign(filteredLibraryHref(asset.id));
                }}
              />
            ) : (
              <AssetEditor
                context={context}
                onSaved={(asset, newerInput) => {
                  directory.refresh();
                  if (!newerInput) {
                    const savedFilters = new URLSearchParams(filters);
                    savedFilters.set('type', asset.type);
                    savedFilters.set('mine', '1');
                    location.assign(filteredLibraryHref(asset.id, undefined, savedFilters));
                  }
                }}
              />
            )}
          </Panel>
        </div>
      )}
      <div hidden={creating}>
        {installedFile ? (
          <InstalledLibraryModule
            key={`${installedFile}:${catalogDigest}`}
            file={installedFile}
            catalogDigest={catalogDigest}
            filters={filters}
          />
        ) : selected ? (
          <div class="research-content">
            <nav class="research-breadcrumb" aria-label={tx('返回目录', 'Back to directory')}>
              <a href={filteredLibraryHref(undefined, undefined, filters)}>← {tx('返回目录', 'Back to directory')}</a>
              <span>
                {nameOf(type)}
                {mine ? ` · ${tx('我的资源', 'My resources')}` : ''}
              </span>
            </nav>
            <ErrorBox message={detail.error} />
            {detail.data ? (
              <Asset
                key={selected}
                asset={detail.data.item}
                context={context}
                refresh={detail.refresh}
                selection={selection}
                choose={choose}
              />
            ) : (
              <Panel
                title={
                  detail.loading
                    ? tx('正在读取资源…', 'Loading resource…')
                    : tx('资源暂不可查看', 'Resource unavailable')
                }
              >
                <Empty>
                  {detail.loading
                    ? tx('正在读取内容与版本。', 'Loading contents and versions.')
                    : tx(
                        '可返回目录选择其他资源，或重试读取。',
                        'Return to the directory to choose another resource, or reload this one.',
                      )}
                </Empty>
                {!detail.loading && (
                  <button class="button" type="button" onClick={detail.refresh}>
                    {tx('重新读取资源', 'Reload resource')}
                  </button>
                )}
              </Panel>
            )}
          </div>
        ) : (
          <div class="research-library-browser">
            {showingAssets && (
              <div class="research-library-section-title">
                <h2>
                  {type === 'mathematics'
                    ? mine
                      ? tx('我的数学库', 'My libraries')
                      : tx('共享数学库', 'Shared libraries')
                    : `${nameOf(type)}${tx('目录', ' directory')}`}
                </h2>
                <p>{kindDescription(type)}</p>
              </div>
            )}
            <div class="research-library-searchbar">
              <Search
                key={`${type === 'mathematics' ? collection : type}:${searchReset}`}
                initial={query}
                label={searchLabel}
                onSearch={value => {
                  setQuery(value);
                  setOffset(0);
                }}
              />
              {type !== 'mathematics' && (
                <Field
                  label={tx('研究领域', 'Research field')}
                  value={area}
                  onInput={value => {
                    setArea(value);
                    setOffset(0);
                  }}
                  placeholder={tx('输入领域', 'Enter a field')}
                />
              )}
              <details class="research-library-filters" open={Boolean(author || environment)}>
                <summary>{tx('更多筛选', 'More filters')}</summary>
                <div class="research-form research-form-row">
                  {type === 'mathematics' && (
                    <Field
                      label={tx('研究领域', 'Research field')}
                      value={area}
                      onInput={value => {
                        setArea(value);
                        setOffset(0);
                      }}
                      placeholder={tx('输入领域', 'Enter a field')}
                    />
                  )}
                  {showingAssets && (
                    <Field label={tx('按作者 ID 筛选', 'Filter by author ID')} value={author} onInput={setAuthor} />
                  )}
                  {type === 'mathematics' && (
                    <label>
                      {tx('按证明环境筛选', 'Filter by proof environment')}
                      <select
                        data-library-environment
                        value={environment}
                        onChange={event => {
                          setEnvironment(event.currentTarget.value);
                          setOffset(0);
                        }}
                      >
                        {hasTarget && (
                          <option value="target">{tx('与当前步骤相同的环境', 'Same environment as this step')}</option>
                        )}
                        <option value="">{tx('全部环境', 'All environments')}</option>
                        <option value="mathlib">mathlib</option>
                        <option value="standard">Lean standard</option>
                      </select>
                    </label>
                  )}
                </div>
              </details>
            </div>
            {type === 'mathematics' && collection === 'lean' ? (
              <InstalledLibraryDirectory
                query={query}
                area={area}
                environment={actualEnvironment}
                offset={offset}
                onOffset={setOffset}
                onArea={value => {
                  setArea(value);
                  setOffset(0);
                }}
                onReset={() => {
                  setQuery('');
                  setArea('');
                  setAuthor('');
                  setEnvironment('');
                  setOffset(0);
                  setSearchReset(value => value + 1);
                  requestAnimationFrame(() =>
                    document
                      .querySelector<HTMLInputElement>('.research-library-searchbar input[type="search"]')
                      ?.focus(),
                  );
                }}
                onQuery={value => {
                  setQuery(value);
                  setArea('');
                  setAuthor('');
                  setEnvironment('');
                  setOffset(0);
                  setSearchReset(previous => previous + 1);
                }}
                filters={filters}
              />
            ) : (
              <>
                <ErrorBox message={directory.error} />
                {directory.error && (
                  <button class="button" type="button" onClick={directory.refresh}>
                    {tx('重新读取共享成果', 'Reload shared resources')}
                  </button>
                )}
                {directory.loading && (
                  <p class="research-status" role="status">
                    {tx('正在读取目录…', 'Loading directory…')}
                  </p>
                )}
                {directory.data && (
                  <DirectoryResults
                    assets={directory.data.items}
                    mine={mine}
                    mathematics={type === 'mathematics'}
                    environment={actualEnvironment}
                    target={target}
                    query={query}
                    filterQuery={filterQuery}
                  />
                )}
                {target && query.trim() && (
                  <button class="text-button" type="button" onClick={() => search('')}>
                    {tx('清空检索词，查看环境内全部成果', 'Clear keywords and show all results in this environment')}
                  </button>
                )}
              </>
            )}
            {showingAssets && (
              <p class="research-field-note">
                {tx(
                  '加入配置选择后可检查依赖与环境，再带入工作台。新研究启动前会固定完整版本和依赖。',
                  'Add fixed versions to your selection, check their dependencies and environment, then open the workbench. Versions and dependencies are frozen before research starts.',
                )}
              </p>
            )}
          </div>
        )}

        <ErrorBox message={storageError} />
        {selection.length > 0 && (
          <Selection
            selection={selection}
            remove={choose}
            clear={clear}
            assets={directory.data?.items ?? []}
            authenticated={context.session.authenticated}
          />
        )}
      </div>
    </div>
  );
}

type DirectoryRuntime = {
  render_research_library_directory(
    host: HTMLElement,
    assets: ResearchAsset[],
    filters: { mine: boolean; mathematics: boolean; environment: string; target?: string; filterKeywords: boolean },
    terms: string[],
    href: (id: string, version?: string) => string,
    english: boolean,
  ): void;
};

function DirectoryResults({
  assets,
  mine,
  mathematics,
  environment,
  target,
  query,
  filterQuery,
}: {
  assets: ResearchAsset[];
  mine: boolean;
  mathematics: boolean;
  environment: string;
  target?: ResearchLibraryDiscovery;
  query: string;
  filterQuery: string;
}) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = host.current;
    if (!element) return;
    let active = true;
    void loadLeanSource()
      .then(runtime => {
        if (!active) return;
        if (!runtime) throw new Error('Missing workbench runtime');
        const { render_research_library_directory } = runtime as typeof runtime & DirectoryRuntime;
        const keyword = query.trim();
        const terms = keyword ? keyword.split(/\s+/u).slice(0, 10) : target ? discoverySuggestedTerms(target) : [];
        const filters = new URLSearchParams(filterQuery);
        render_research_library_directory(
          element,
          assets,
          { mine, mathematics, environment, target: target?.environment, filterKeywords: Boolean(keyword) },
          terms,
          (id, version) => filteredLibraryHref(id, version, filters),
          locale === 'en',
        );
      })
      .catch(() => {
        if (active) element.textContent = tx('暂时无法读取目录。', 'Could not load the directory.');
      });
    return () => {
      active = false;
    };
  }, [assets, mine, mathematics, environment, target, query, filterQuery]);
  return <div ref={host} style={{ display: 'contents' }} />;
}

function RunAssetCreator({
  runId,
  parameters,
  onSaved,
}: {
  runId: string;
  parameters: URLSearchParams;
  onSaved: (asset: ResearchAsset, newerInput: boolean) => void;
}) {
  const query = new URLSearchParams({ run: runId });
  for (const name of ['task', 'taskVersion', 'commit'])
    if (parameters.has(name)) query.set(name, parameters.get(name)!);
  return <MathDraft prefillQuery={query.toString()} onSaved={onSaved} />;
}

function Asset({
  asset,
  context,
  refresh,
  selection,
  choose,
}: {
  asset: ResearchAsset;
  context: ResearchContext;
  refresh: () => void;
  selection: ResearchReleaseRef[];
  choose: (ref: ResearchReleaseRef) => void;
}) {
  const author = useResource<Item<ResearcherProfile>>(`${base}/people/${enc(asset.authorId)}`);
  const [version, setVersion] = useState(
      new URLSearchParams(location.search).get('version') ??
        asset.release?.version ??
        (asset.editable ? asset.releases.at(-1)?.version : '') ??
        '',
    ),
    [editing, setEditing] = useState(false),
    [editorKey, setEditorKey] = useState(0),
    [publicationId, setPublicationId] = useState(() => {
      try {
        return sessionStorage.getItem(`theoremos.research.publication.${asset.id}`) ?? '';
      } catch {
        return '';
      }
    });
  const [editorMounted, setEditorMounted] = useState(false);
  const [loadedDraft, setLoadedDraft] = useState<ResearchAsset>(),
    [loadingDraft, setLoadingDraft] = useState(false),
    [draftError, setDraftError] = useState('');
  const draftLock = useRef(false),
    editorAsset = loadedDraft && loadedDraft.revision > asset.revision ? loadedDraft : asset;
  const loadDraft = async () => {
    if (draftLock.current) return;
    draftLock.current = true;
    setLoadingDraft(true);
    setDraftError('');
    try {
      const { item } = await api<Item<ResearchAsset>>(`${base}/library/${enc(asset.id)}`);
      setLoadedDraft(item);
      setEditorKey(value => value + 1);
      refresh();
    } catch (cause) {
      setDraftError(errorText(cause));
    } finally {
      draftLock.current = false;
      setLoadingDraft(false);
    }
  };
  const releaseResult = useResource<Item<ResearchAssetRelease>>(
    version ? `${base}/library/${enc(asset.id)}/releases/${enc(version)}` : undefined,
  );
  const unavailable = [401, 403, 404].includes(releaseResult.errorStatus ?? 0);
  const release = unavailable
    ? undefined
    : (releaseResult.data?.item ?? (asset.release?.version === version ? asset.release : undefined));
  const [forkVersions, setForkVersions] = useState<string[]>([]);
  useEffect(() => {
    if (release)
      setForkVersions(previous => (previous.includes(release.version) ? previous : [...previous, release.version]));
  }, [release?.version]);
  const forPublication = (publication: ResearchPublication) => {
    setPublicationId(publication.id);
    try {
      sessionStorage.setItem(`theoremos.research.publication.${asset.id}`, publication.id);
    } catch {
      /* The publication remains visible in this page. */
    }
  };
  const published = (publication: ResearchPublication) => {
    refresh();
    if (publication.release) setVersion(publication.release.version);
  };
  const useVersion = (selectedVersion = release?.version) => {
    if (!selectedVersion) return;
    const ref = { assetId: asset.id, version: selectedVersion },
      next = [...selection.filter(item => item.assetId !== asset.id), ref];
    const parameters = new URLSearchParams({ researchAsset: ref.assetId, researchVersion: ref.version, lang: locale });
    try {
      if (!context.session.authenticated) parameters.set('libraryReturn', rememberLibraryEntry(next));
      else if (!saveSelection(next)) throw new Error('selection_storage_unavailable');
      location.assign(`./?${parameters}`);
    } catch {
      setDraftError(
        tx(
          '未能保存成果选择，请登录后在这个版本页重试。',
          'Could not save the selection. Sign in and try again from this release.',
        ),
      );
    }
  };
  const shown = release ?? asset.release ?? asset,
    shownTime = release?.createdAt ?? asset.release?.createdAt ?? asset.updatedAt;
  const withdrawn = Boolean(asset.releases.find(item => item.version === version)?.withdrawn);
  const unpublished = asset.editable && !asset.releases.length;
  const draftActions = (
    <button
      type="button"
      class="button"
      onClick={() => {
        setEditorMounted(true);
        setEditing(value => !value);
      }}
      aria-expanded={editing}
    >
      {editing ? tx('收起编辑器', 'Close editor') : tx('编辑草稿', 'Edit draft')}
    </button>
  );
  return (
    <>
      <Panel
        id="research-library-asset"
        title={shown.name}
        note={unpublished ? tx('个人草稿', 'Personal draft') : undefined}
        actions={unpublished ? draftActions : undefined}
      >
        {asset.releases.length > 0 && (
          <label class="research-field">
            {tx('查看固定版本', 'View a fixed version')}
            <select
              value={version}
              onChange={event => {
                setVersion(event.currentTarget.value);
                const next = new URL(location.href);
                next.searchParams.set('version', event.currentTarget.value);
                history.replaceState(null, '', next);
              }}
            >
              {asset.releases
                .filter(item => !item.withdrawn || asset.editable)
                .map(item => (
                  <option key={item.version} value={item.version}>
                    {item.version} · {item.license} · {stamp(item.createdAt)}
                    {item.withdrawn ? ` · ${tx('已撤回', 'Withdrawn')}` : ''}
                  </option>
                ))}
            </select>
          </label>
        )}
        <div class="research-item-meta">
          <span>{nameOf(asset.type)}</span>
          <a href={personHref(asset.authorId)}>{author.data?.item.displayName ?? asset.authorId}</a>
          {release && <span>{release.license}</span>}
          <State value={shown.visibility} />
          <span>{shown.area}</span>
          <time dateTime={shownTime}>{stamp(shownTime)}</time>
        </div>
        <div class="research-description">
          <RichProse text={shown.description || tx('暂无用途说明。', 'No description yet.')} />
        </div>
        <details>
          <summary>{tx('来源与资产身份', 'Source and asset identity')}</summary>
          <dl class="research-facts">
            <div>
              <dt>{tx('资产 ID', 'Asset ID')}</dt>
              <dd>{asset.id}</dd>
            </div>
            {asset.derivedFrom && (
              <div>
                <dt>{tx('派生来源', 'Derived from')}</dt>
                <dd>
                  <a href={filteredLibraryHref(asset.derivedFrom.assetId, asset.derivedFrom.version)}>
                    {asset.derivedFrom.assetId}@{asset.derivedFrom.version}
                  </a>
                </dd>
              </div>
            )}
          </dl>
        </details>
        {unpublished ? (
          <p class="research-status">
            {tx(
              '发布检查完成后，才能作为固定版本使用。',
              'Publish and complete validation before using this as a fixed version.',
            )}
          </p>
        ) : (
          !asset.releases.length && <Empty>{tx('尚无已发布版本。', 'No published versions yet.')}</Empty>
        )}
        <ErrorBox message={releaseResult.error} />
        {releaseResult.error && (
          <button class="text-button" type="button" onClick={releaseResult.refresh}>
            {tx('重新读取版本', 'Reload release')}
          </button>
        )}
        <ErrorBox message={draftError} />
        {release && (
          <>
            {withdrawn && (
              <p class="research-status">
                {tx(
                  '此版本已撤回，不能加入新的研究配置。',
                  'This version is withdrawn and cannot be added to a new research configuration.',
                )}
              </p>
            )}
            <div class="research-actions">
              <button class="button button-primary" type="button" disabled={withdrawn} onClick={() => useVersion()}>
                {tx('用于新研究', 'Use in new research')}
              </button>
              <button
                class="button"
                type="button"
                disabled={withdrawn}
                aria-pressed={selection.some(ref => ref.assetId === asset.id && ref.version === release.version)}
                onClick={() => choose({ assetId: asset.id, version: release.version })}
              >
                {selection.some(ref => ref.assetId === asset.id && ref.version === release.version)
                  ? tx('已加入配置选择', 'In configuration selection')
                  : tx('加入配置选择', 'Add to configuration')}
              </button>
              <a
                class="button"
                href={`${base}/library/${enc(asset.id)}/releases/${enc(release.version)}?download=1`}
                download
              >
                {tx('下载版本', 'Download release')}
              </a>
            </div>
            <p class="research-field-note">
              {tx(
                '带入工作台只准备研究配置，由你确认后启动。',
                'Opening the workbench prepares a configuration. You choose when to start research.',
              )}
            </p>
            <ReleaseContent release={release} />
            <details>
              <summary>{tx('查看固定版本身份', 'View fixed release identity')}</summary>
              <dl class="research-facts">
                <div>
                  <dt>{tx('版本', 'Version')}</dt>
                  <dd>{release.version}</dd>
                </div>
                <div>
                  <dt>{tx('内容摘要', 'Content digest')}</dt>
                  <dd>{release.digest}</dd>
                </div>
              </dl>
            </details>
            <div class="research-actions">
              <BookmarkControl
                key={`${asset.id}:${release.version}`}
                context={context}
                target={{ kind: 'release', assetId: asset.id, version: release.version, digest: release.digest }}
              />
              <AssetFollowControl context={context} assetId={asset.id} version={release.version} />
            </div>
            {release.releaseNotes && (
              <>
                <h3>{tx('作者更新说明', 'Author’s release notes')}</h3>
                <RichProse text={release.releaseNotes} />
              </>
            )}
            <LibraryTrial key={`trial:${asset.id}:${release.digest}`} release={release} context={context} />
            <ReleaseComparison
              key={`${asset.id}:${release.version}`}
              asset={asset}
              selectedVersion={release.version}
              useVersion={useVersion}
            />
            {asset.editable && (
              <Withdraw
                asset={asset}
                version={release.version}
                refresh={() => {
                  refresh();
                  releaseResult.refresh();
                }}
              />
            )}
          </>
        )}
        {forkVersions.map(forkVersion => (
          <div key={forkVersion} hidden={release?.version !== forkVersion || withdrawn}>
            <Fork asset={asset} version={forkVersion} />
          </div>
        ))}
      </Panel>
      {asset.editable && !unpublished && (
        <Panel
          title={tx('个人草稿', 'Personal draft')}
          note={tx(
            '草稿用于继续编辑；上方固定版本保留发布时的内容。',
            'Continue editing the draft here. Fixed versions above retain their published contents.',
          )}
          actions={draftActions}
        >
          <p class="research-item-title">{asset.name}</p>
          <div class="research-item-meta">
            <State value={asset.visibility} />
            <span>{asset.area}</span>
            <time dateTime={asset.updatedAt}>{stamp(asset.updatedAt)}</time>
          </div>
        </Panel>
      )}
      {editorMounted && (
        <div hidden={!editing}>
          <Panel
            title={tx('编辑草稿', 'Edit draft')}
            actions={
              <button class="text-button" type="button" disabled={loadingDraft} onClick={() => void loadDraft()}>
                {tx('载入最新草稿', 'Load latest draft')}
              </button>
            }
          >
            <ErrorBox message={draftError} />
            {editorAsset.type === 'mathematics' ? (
              <MathDraft
                key={editorKey}
                asset={editorAsset}
                disabled={loadingDraft}
                onSaved={item => {
                  setLoadedDraft(item);
                  refresh();
                }}
              />
            ) : (
              <AssetEditor
                key={editorKey}
                asset={editorAsset}
                context={context}
                disabled={loadingDraft}
                onSaved={item => {
                  setLoadedDraft(item);
                  refresh();
                }}
              />
            )}
          </Panel>
        </div>
      )}
      {asset.editable && (
        <Panel
          title={tx('发布固定版本', 'Publish a fixed version')}
          note={tx(
            '发布前请审阅草稿；只有你选择公开的版本会进入共享目录。',
            'Review the draft before publishing. Only versions you make public appear in the shared directory.',
          )}
        >
          <Publish asset={asset} onPublication={forPublication} />
          {publicationId && <Publication key={publicationId} id={publicationId} completed={published} />}
        </Panel>
      )}
    </>
  );
}

function Publication({ id, completed }: { id: string; completed: (publication: ResearchPublication) => void }) {
  const [polling, setPolling] = useState(true),
    called = useRef(false),
    onCompleted = useRef(completed);
  onCompleted.current = completed;
  const result = useResource<Item<ResearchPublication>>(`${base}/publications/${enc(id)}`, polling ? 1800 : 0);
  useEffect(() => {
    const item = result.data?.item;
    if (!item || !['completed', 'failed'].includes(item.status)) return;
    setPolling(false);
    if (item.status === 'completed' && !called.current) {
      called.current = true;
      onCompleted.current(item);
    }
  }, [result.data?.item.status]);
  return (
    <div class="research-publication" role="status">
      <ErrorBox message={result.error} />
      {result.data && (
        <>
          <p>
            {tx('发布状态：', 'Publication: ')}
            <State value={result.data.item.status} />
          </p>
          {result.data.item.reason && <ErrorBox message={result.data.item.reason} />}
          {result.data.item.release && (
            <a href={filteredLibraryHref(result.data.item.release.assetId, result.data.item.release.version)}>
              {tx('查看发布版本', 'View release')}
            </a>
          )}
        </>
      )}
    </div>
  );
}

function Fork({ asset, version }: { asset: ResearchAsset; version: string }) {
  const [name, setName] = useState(''),
    action = useMutation();
  return (
    <details>
      <summary>{tx('复制到个人空间并修改', 'Fork into my space')}</summary>
      <form
        class="research-form"
        onSubmit={event => {
          event.preventDefault();
          void action.run<Item<ResearchAsset>>(
            'POST',
            `${base}/library/${enc(asset.id)}/fork`,
            { version, ...(name.trim() ? { name: name.trim() } : {}) },
            result => location.assign(filteredLibraryHref(result.item.id)),
          );
        }}
      >
        <Field label={tx('新名称（可选）', 'New name (optional)')} value={name} onInput={setName} maxLength={160} />
        <MutationState action={action} />
        <button class="button" type="submit" disabled={action.busy}>
          {tx('创建私有派生草稿', 'Create private fork')}
        </button>
      </form>
    </details>
  );
}
function Selection({
  selection,
  remove,
  clear,
  assets,
  authenticated,
}: {
  selection: ResearchReleaseRef[];
  remove: (ref: ResearchReleaseRef) => void;
  clear: () => void;
  assets: ResearchAsset[];
  authenticated: boolean;
}) {
  const open = (environment: WebEnvironment) => {
    const first = selection[0];
    if (!first) return;
    const parameters = new URLSearchParams({
      researchAsset: first.assetId,
      researchVersion: first.version,
      lang: locale,
    });
    try {
      if (!authenticated) {
        parameters.set('libraryReturn', rememberLibraryEntry(selection, environment));
      } else if (!saveSelection(selection, environment)) {
        throw new Error('selection_storage_unavailable');
      }
    } catch {
      throw new Error(
        tx(
          '浏览器未能保存组合，请从每个版本的「用于新研究」入口带入。',
          'The browser could not save the selection. Use each release’s “Use in new research” action.',
        ),
      );
    }
    location.assign(`./?${parameters}`);
  };
  return (
    <LibrarySelection
      selection={selection}
      releases={selection.map(ref => ({
        assetId: ref.assetId,
        version: ref.version,
        name: assets.find(asset => asset.id === ref.assetId)?.name ?? ref.assetId,
        href: filteredLibraryHref(ref.assetId, ref.version),
      }))}
      remove={remove}
      clear={clear}
      open={open}
    />
  );
}
