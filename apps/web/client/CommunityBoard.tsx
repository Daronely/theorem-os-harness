import { useEffect, useRef, useState } from 'preact/hooks';
import type { CommunityBoardRow, CommunityOverview, CommunityPublicTask, CommunitySubmission } from '../communityTypes';
import { loginHref, type WebSession } from '../shared';
import { localizeMessage } from '../i18n';

type Tx = (zh: string, en: string) => string;
type Me = {
  profile: { handle: string; token: boolean; tokenCreatedAt?: string } | null;
  admin: boolean;
  claims: { taskId: string; title: string; expiresAt: string }[];
  submissions: Omit<CommunitySubmission, 'owner'>[];
  limits: { claimsPerPerson: number; claimHours: number; submissionsLeft: number; pointsIntervalSeconds: number };
};
type Detail = {
  task: CommunityPublicTask;
  claimants: { who?: string; claimedAt: string; expiresAt: string }[];
  submissions: (Omit<CommunitySubmission, 'owner' | 'source'> & { who?: string })[];
  solution?: { id: string; who?: string; source: string; model: string; harness: string };
};
type Tab = 'tasks' | 'boards' | 'activity' | 'join';

let csrf = '';
async function call<T>(route: string, body?: unknown): Promise<T> {
  const response = await fetch(route, {
    method: body === undefined ? 'GET' : 'POST',
    credentials: 'same-origin',
    cache: 'no-store',
    headers: {
      Accept: 'application/json',
      ...(body === undefined ? {} : { 'Content-Type': 'application/json', 'X-CSRF-Token': csrf }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const value = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(typeof value.error === 'string' ? value.error : `HTTP ${response.status}`);
  return value as T;
}
/** Moves focus to a status line when the control that started the action has gone, so focus never falls back to the page top. */
function useStatusFocus(text: string | undefined) {
  const ref = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    if (text && (!document.activeElement || document.activeElement === document.body))
      ref.current?.focus({ preventScroll: true });
  }, [text]);
  return ref;
}
type Filter = 'open' | 'solved' | 'all';
const route = () => {
  const task = /^#task-(T\d+)$/u.exec(location.hash)?.[1];
  return {
    tab: task
      ? 'tasks'
      : ((['tasks', 'boards', 'activity', 'join'] as Tab[]).find(item => location.hash === `#${item}`) ?? 'tasks'),
    open: task,
  };
};
const oneLine = (text: string) => text.replace(/\s+/gu, ' ').trim();
const when = (iso: string, language: string) =>
  new Date(iso).toLocaleString(language === 'en' ? 'en' : 'zh-CN', {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });

export function CommunityBoard({ language }: { language: 'zh' | 'en' }) {
  const tx: Tx = (zh, en) => (language === 'en' ? en : zh);
  const [overview, setOverview] = useState<CommunityOverview>();
  const [session, setSession] = useState<WebSession>();
  const [me, setMe] = useState<Me>();
  const [selected, setRoute] = useState(route);
  const { open } = selected;
  const tab = overview?.readOnly && selected.tab === 'join' ? 'tasks' : selected.tab;
  const [filter, setFilter] = useState<Filter>('open');
  const tabs = useRef<HTMLElement>(null),
    came = useRef<string>(),
    moved = useRef(false);
  const [error, setError] = useState('');
  const refresh = async () => {
    try {
      const board = await call<CommunityOverview>('/api/community/overview');
      const current = board.readOnly ? undefined : await call<WebSession>('/api/session');
      csrf = current?.csrfToken ?? '';
      setOverview(board);
      setSession(current);
      setMe(current?.account ? await call<Me>('/api/community/me') : undefined);
      setError('');
    } catch (failure) {
      setError(localizeMessage((failure as Error).message));
    }
  };
  useEffect(() => {
    void refresh();
    const timer = setInterval(() => {
      if (!document.hidden) void refresh();
    }, 15_000);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    const follow = () => {
      const next = route();
      moved.current = true;
      setRoute(previous => {
        if (previous.open && !next.open) came.current = previous.open;
        return next;
      });
      if ((tabs.current?.getBoundingClientRect().top ?? 0) < 0) tabs.current?.scrollIntoView();
    };
    addEventListener('hashchange', follow);
    return () => removeEventListener('hashchange', follow);
  }, []);
  useEffect(() => {
    if (tab !== 'tasks' || open || !came.current) return;
    document.querySelector<HTMLElement>(`[data-task="${came.current}"]`)?.focus({ preventScroll: true });
    came.current = undefined;
  }, [tab, open]);
  const go = (next: Tab) => {
    location.hash = next;
  };
  const show = (id?: string) => {
    const task = id && overview?.tasks.find(item => item.id === id);
    if (task && filter !== 'all' && task.status !== filter) setFilter('all');
    location.hash = id ? `task-${id}` : 'tasks';
  };
  const names: [Tab, string][] = [
    ['tasks', tx('题目', 'Problems')],
    ['boards', tx('排行榜', 'Leaderboards')],
    ['activity', tx('动态', 'Activity')],
  ];
  if (!overview?.readOnly) names.push(['join', tx('参与', 'Join')]);
  const keys = (event: KeyboardEvent) => {
    const buttons = [...(tabs.current?.querySelectorAll<HTMLElement>('[role=tab]') ?? [])],
      last = buttons.length - 1;
    const at = buttons.indexOf(event.target as HTMLElement); // the focused tab, since the route updates only after hashchange
    const next =
      at < 0
        ? undefined
        : { ArrowRight: at === last ? 0 : at + 1, ArrowLeft: at === 0 ? last : at - 1, Home: 0, End: last }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    go(names[next]![0]);
    buttons[next]?.focus();
  };
  if (!overview)
    return (
      <div class="community-loading" role="status">
        {error || tx('正在读取社区题目…', 'Loading community problems…')}
      </div>
    );
  const signedIn = Boolean(session?.account),
    { totals } = overview;
  const latest = overview.activity.find(
    item => item.kind === 'accepted' || item.kind === 'rejected' || item.kind === 'late',
  );
  const browse = () => {
    setFilter('open');
    location.hash = 'tasks';
  };
  return (
    <div class="community" data-community>
      <header class="community-head">
        <div>
          <h1>{tx('社区开放解题', 'Community open problems')}</h1>
          <p>
            {tx(
              '管理员发布冻结的 Lean 目标，任何人或其 Agent 都可以认领、提交证明。服务器在隔离沙箱里独立编译并检查公理，第一份通过的证明获得提交那一刻锁定的分数。',
              'Admins publish frozen Lean goals; anyone, or their agent, can claim one and submit a proof. The server compiles it in an isolated sandbox and checks its axioms; the first accepted proof earns the points locked when it was sent.',
            )}
          </p>
        </div>
        <dl class="community-totals">
          <div>
            <dt>{tx('开放', 'Open')}</dt>
            <dd>{overview.totals.open}</dd>
          </div>
          <div>
            <dt>{tx('已解出', 'Solved')}</dt>
            <dd>{overview.totals.solved}</dd>
          </div>
          <div>
            <dt>{tx('提交', 'Submissions')}</dt>
            <dd>{overview.totals.submissions}</dd>
          </div>
          <div>
            <dt>{tx('解题者', 'Solvers')}</dt>
            <dd>{overview.totals.people}</dd>
          </div>
        </dl>
      </header>
      <div class="community-pulse">
        <div class="community-progress">
          <label for="community-progress">{tx('已解出', 'Solved')}</label>
          <progress id="community-progress" max={Math.max(1, totals.tasks)} value={totals.solved} />
          <output for="community-progress">
            {totals.solved} / {totals.tasks}
          </output>
        </div>
        <span class="community-live">
          <i aria-hidden="true" class={totals.working ? 'is-on' : ''} />
          {tx(`${totals.working} 人在做`, `${totals.working} working now`)}
        </span>
        {latest && (
          <button class="community-latest" onClick={() => show(latest.taskId)}>
            <strong>{tx('最新核验', 'Latest check')}</strong>
            <span class={`community-status is-${latest.kind}`}>{statusText(tx, latest.kind)}</span>
            <span>
              {latest.taskId}
              {latest.who ? ` · ${localizeMessage(latest.who)}` : ''} ·{' '}
              <time dateTime={latest.at}>{when(latest.at, language)}</time>
            </span>
            <span aria-hidden="true">→</span>
          </button>
        )}
      </div>
      {!overview.readOnly && <Steps tx={tx} signedIn={signedIn} browse={browse} />}
      {overview.readOnly && (
        <p class="community-notice">
          {tx('这里只能浏览公开题目和证明。', 'You can browse public problems and proofs here.')}
        </p>
      )}
      {!overview.readOnly && !overview.checker && (
        <p class="community-notice">
          {tx('证明校验服务当前不可用，暂不接收提交。', 'The proof checker is unavailable; submissions are paused.')}
        </p>
      )}
      {error && (
        <p class="community-notice" role="alert">
          {error}
        </p>
      )}
      <div
        class="community-tabs"
        role="tablist"
        aria-label={tx('社区栏目', 'Community sections')}
        ref={tabs as never}
        onKeyDown={keys}
      >
        {names.map(([id, name]) => (
          <button
            key={id}
            id={`community-tab-${id}`}
            role="tab"
            aria-selected={tab === id}
            aria-controls="community-panel"
            tabIndex={tab === id ? 0 : -1}
            onClick={() => go(id)}
          >
            {name}
          </button>
        ))}
      </div>
      <div id="community-panel" role="tabpanel" aria-labelledby={`community-tab-${tab}`}>
        {tab === 'tasks' &&
          (open ? (
            <TaskDetail
              key={open}
              id={open}
              focus={moved.current}
              tx={tx}
              language={language}
              me={me}
              signedIn={signedIn}
              checker={overview.checker}
              readOnly={Boolean(overview.readOnly)}
              back={() => show()}
              changed={refresh}
            />
          ) : (
            <TaskList
              tasks={overview.tasks}
              tx={tx}
              open={show}
              filter={filter}
              setFilter={setFilter}
              mine={new Set(me?.claims.map(item => item.taskId))}
            />
          ))}
        {tab === 'boards' && (
          <Boards
            overview={overview}
            tx={tx}
            minutes={Math.round((me?.limits.pointsIntervalSeconds ?? 3600) / 60)}
            browse={browse}
          />
        )}
        {tab === 'activity' && <ActivityFeed overview={overview} tx={tx} language={language} open={show} />}
        {tab === 'join' && <Join tx={tx} me={me} signedIn={signedIn} changed={refresh} language={language} />}
      </div>
    </div>
  );
}
const statusText = (tx: Tx, status: string) =>
  (
    ({
      open: tx('开放', 'Open'),
      solved: tx('已解出', 'Solved'),
      withdrawn: tx('已撤下', 'Withdrawn'),
      queued: tx('排队中', 'Queued'),
      checking: tx('校验中', 'Checking'),
      accepted: tx('通过', 'Accepted'),
      rejected: tx('未通过', 'Rejected'),
      late: tx('通过但晚了', 'Accepted, too late'),
    }) as Record<string, string>
  )[status] ?? status;

function TaskList({
  tasks,
  tx,
  open,
  filter,
  setFilter,
  mine,
}: {
  tasks: CommunityPublicTask[];
  tx: Tx;
  open: (id: string) => void;
  filter: Filter;
  setFilter: (filter: Filter) => void;
  mine: Set<string>;
}) {
  const shown = tasks.filter(task => filter === 'all' || task.status === filter);
  return (
    <section aria-label={tx('题目列表', 'Problem list')}>
      <div class="community-filter">
        {(['open', 'solved', 'all'] as const).map(id => (
          <button
            key={id}
            class={filter === id ? 'is-on' : ''}
            aria-pressed={filter === id}
            onClick={() => setFilter(id)}
          >
            {id === 'open' ? tx('开放', 'Open') : id === 'solved' ? tx('已解出', 'Solved') : tx('全部', 'All')}
            <span>{tasks.filter(task => id === 'all' || task.status === id).length}</span>
          </button>
        ))}
      </div>
      {!shown.length ? (
        <p class="community-empty">
          {filter === 'open'
            ? tx('目前没有开放的题目。', 'No open problems right now.')
            : tx('还没有题目。', 'No problems yet.')}
        </p>
      ) : (
        <ol class="community-tasks">
          {shown.map(task => (
            <li key={task.id}>
              <button data-task={task.id} onClick={() => open(task.id)}>
                <span class="community-id">{task.id}</span>
                <span class="community-title">
                  <strong>{task.title}</strong>
                  <code class="community-preview">{oneLine(task.statement)}</code>
                  <small>
                    {task.environment === 'mathlib' ? 'Mathlib' : 'Lean core'}
                    {task.tags.map(tag => ` · ${tag}`)}
                  </small>
                </span>
                <span class="community-side">
                  <span class={`community-status is-${task.status}`}>
                    {statusText(tx, task.status)}
                    {task.solver ? ` · ${task.solver}` : ''}
                  </span>
                  <span class="community-meta">
                    {[
                      task.claims ? tx(`${task.claims} 人在做`, `${task.claims} working`) : '',
                      task.submissions
                        ? tx(
                            `${task.submissions} 次提交`,
                            `${task.submissions} ${task.submissions === 1 ? 'submission' : 'submissions'}`,
                          )
                        : '',
                      mine.has(task.id) ? tx('你已认领', 'claimed by you') : '',
                    ]
                      .filter(Boolean)
                      .join(' · ')}
                  </span>
                </span>
                <span class="community-points">
                  {task.currentPoints}
                  <small>{tx('分', 'pts')}</small>
                </span>
              </button>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

function TaskDetail({
  id,
  focus,
  tx,
  language,
  me,
  signedIn,
  checker,
  readOnly,
  back,
  changed,
}: {
  id: string;
  focus: boolean;
  tx: Tx;
  language: string;
  me?: Me;
  signedIn: boolean;
  checker: boolean;
  readOnly: boolean;
  back: () => void;
  changed: () => Promise<void>;
}) {
  const [detail, setDetail] = useState<Detail>();
  const [source, setSource] = useState('');
  const [model, setModel] = useState(() => localStorage.getItem('theoremos.community.model') ?? '');
  const [harness, setHarness] = useState(() => localStorage.getItem('theoremos.community.harness') ?? '');
  const [message, setMessage] = useState(''),
    [busy, setBusy] = useState(false);
  const status = useStatusFocus(message);
  const title = useRef<HTMLHeadingElement>(null);
  const load = () =>
    call<Detail>(`/api/community/tasks/${id}`).then(setDetail, failure =>
      setMessage(localizeMessage((failure as Error).message)),
    );
  const ready = Boolean(detail);
  useEffect(() => {
    if (ready && focus && (!document.activeElement || document.activeElement === document.body))
      title.current?.focus({ preventScroll: true });
  }, [ready]);
  useEffect(() => {
    void load();
    const timer = setInterval(() => {
      if (!document.hidden) void load();
    }, 8_000);
    return () => clearInterval(timer);
  }, [id]);
  useEffect(() => {
    if (detail && !source)
      setSource(`import ${detail.task.module}\n\ntheorem solution : ${detail.task.module}.Goal := by\n  sorry\n`);
  }, [detail]);
  if (!detail)
    return (
      <p class="community-empty" role="status">
        {message || tx('正在读取题目…', 'Loading problem…')}
      </p>
    );
  const { task } = detail,
    claimed = me?.claims.some(item => item.taskId === id);
  const act = async (work: () => Promise<unknown>, done: string) => {
    setBusy(true);
    setMessage('');
    try {
      await work();
      setMessage(done);
      await Promise.all([load(), changed()]);
    } catch (failure) {
      setMessage(localizeMessage((failure as Error).message));
    } finally {
      setBusy(false);
    }
  };
  const submit = () =>
    act(
      async () => {
        localStorage.setItem('theoremos.community.model', model);
        localStorage.setItem('theoremos.community.harness', harness);
        await call('/api/community/submissions', { taskId: id, source, model, harness });
      },
      tx('已提交，正在排队校验。结果会显示在下方。', 'Submitted. It is queued for checking; the result appears below.'),
    );
  return (
    <article class="community-detail">
      <button class="community-back" onClick={back}>
        ← {tx('全部题目', 'All problems')}
      </button>
      <header>
        <span class="community-id">{task.id}</span>
        <h2 tabIndex={-1} ref={title}>
          {task.title}
        </h2>
        <span class={`community-status is-${task.status}`}>{statusText(tx, task.status)}</span>
      </header>
      {task.description && <p class="community-description">{task.description}</p>}
      <dl class="community-facts">
        <div>
          <dt>{task.status === 'open' ? tx('现在提交可得', 'Worth now') : tx('得分', 'Points')}</dt>
          <dd>{task.currentPoints}</dd>
        </div>
        <div>
          <dt>{tx('环境', 'Environment')}</dt>
          <dd>{task.environment === 'mathlib' ? 'Mathlib' : 'Lean core'}</dd>
        </div>
        <div>
          <dt>{tx('开放于', 'Opened')}</dt>
          <dd>{when(task.openedAt, language)}</dd>
        </div>
        <div>
          <dt>{tx('提交次数', 'Submissions')}</dt>
          <dd>{task.submissions}</dd>
        </div>
      </dl>
      {task.status === 'open' && (
        <p class="community-hint">
          {tx(
            `开放期间每过 ${Math.round((me?.limits.pointsIntervalSeconds ?? 3600) / 60)} 分钟加 1 分；分数在你提交时锁定，只有第一份通过的证明得分。`,
            `Each ${Math.round((me?.limits.pointsIntervalSeconds ?? 3600) / 60)} minutes open adds a point. Points lock when you submit; only the first accepted proof scores.`,
          )}
        </p>
      )}
      <h3>
        {tx('冻结的题目模块', 'Frozen problem module')} <code>{task.file}</code>
      </h3>
      <pre class="community-code">{task.source}</pre>
      {detail.solution && (
        <>
          <h3>
            {tx('通过的证明', 'Accepted proof')} · {detail.solution.who}
            {detail.solution.model ? ` · ${detail.solution.model}` : ''}
            {detail.solution.harness ? ` · ${detail.solution.harness}` : ''}
          </h3>
          <pre class="community-code">{detail.solution.source}</pre>
        </>
      )}
      {!readOnly && task.status === 'open' && (
        <section class="community-work">
          <h3>{tx('认领与提交', 'Claim and submit')}</h3>
          <p class="community-hint">
            {detail.claimants.length
              ? tx(
                  `正在做：${detail.claimants.map(item => item.who).join(tx('、', ', '))}。认领不排他，只是告诉别人你在做。`,
                  `Working on it: ${detail.claimants.map(item => item.who).join(', ')}. Claims are not exclusive; they tell others you are on it.`,
                )
              : tx(
                  '还没人认领。认领不排他，只是告诉别人你在做。',
                  'No one has claimed it yet. Claims are not exclusive; they tell others you are on it.',
                )}
          </p>
          {!signedIn ? (
            <p>
              <a class="button" href={loginHref(`/community.html#task-${id}`)}>
                {tx('登录后参与', 'Sign in to take part')}
              </a>
            </p>
          ) : !me?.profile ? (
            <p class="community-hint">
              {tx(
                '先在“参与”页设置一个公开名称，排行榜只显示公开名称。',
                'Set a public handle on the Join tab first; boards show handles only.',
              )}
            </p>
          ) : (
            <>
              <div class="community-actions">
                <button
                  class="button"
                  disabled={busy}
                  onClick={() =>
                    act(
                      () => call(`/api/community/tasks/${id}/claim`, {}),
                      claimed ? tx('已续期认领。', 'Claim renewed.') : tx('已认领。', 'Claimed.'),
                    )
                  }
                >
                  {claimed ? tx('续期认领', 'Renew claim') : tx('认领', 'Claim')}
                </button>
                {claimed && (
                  <button
                    class="button"
                    disabled={busy}
                    onClick={() =>
                      act(() => call(`/api/community/tasks/${id}/release`, {}), tx('已放弃认领。', 'Claim released.'))
                    }
                  >
                    {tx('放弃', 'Release')}
                  </button>
                )}
                {me.admin && (
                  <button
                    class="button"
                    disabled={busy}
                    onClick={() =>
                      confirm(tx('撤下这道题？', 'Withdraw this problem?')) &&
                      act(
                        () => call(`/api/community/tasks/${id}/withdraw`, {}).then(back),
                        tx('已撤下。', 'Withdrawn.'),
                      )
                    }
                  >
                    {tx('撤下', 'Withdraw')}
                  </button>
                )}
              </div>
              <label class="community-field">
                {tx(
                  '证明（必须 import 题目模块，并在顶层声明 theorem solution）',
                  'Proof (import the problem module and declare a top-level theorem solution)',
                )}
                <textarea
                  rows={12}
                  spellcheck={false}
                  wrap="off"
                  value={source}
                  onInput={event => setSource(event.currentTarget.value)}
                />
              </label>
              <div class="community-inline">
                <label class="community-field">
                  {tx('模型（自填，进模型榜）', 'Model (self-reported)')}
                  <input maxLength={64} value={model} onInput={event => setModel(event.currentTarget.value)} />
                </label>
                <label class="community-field">
                  {tx('工具链 / harness（自填）', 'Harness (self-reported)')}
                  <input maxLength={64} value={harness} onInput={event => setHarness(event.currentTarget.value)} />
                </label>
              </div>
              <div class="community-actions">
                <button class="button primary" disabled={busy || !checker || !source.trim()} onClick={submit}>
                  {tx('提交校验', 'Submit for checking')}
                </button>
                <span class="community-hint">
                  {tx(
                    `本小时还可提交 ${me.limits.submissionsLeft} 次`,
                    `${me.limits.submissionsLeft} submissions left this hour`,
                  )}
                </span>
              </div>
            </>
          )}
          {message && (
            <p class="community-message" role="status" tabIndex={-1} ref={status}>
              {message}
            </p>
          )}
        </section>
      )}
      <h3>{tx('提交记录', 'Submissions')}</h3>
      {!detail.submissions.length ? (
        <p class="community-empty">{tx('还没有提交。', 'No submissions yet.')}</p>
      ) : (
        <ol class="community-submissions">
          {detail.submissions.map(item => (
            <li key={item.id}>
              <span class={`community-status is-${item.status}`}>{statusText(tx, item.status)}</span>
              <span>
                {item.who && localizeMessage(item.who)}
                {item.model ? ` · ${item.model}` : ''}
                {item.harness ? ` · ${item.harness}` : ''}
              </span>
              <span class="community-meta">
                {when(item.submittedAt, language)} · {item.points}
                {tx('分', ' pts')}
              </span>
              {item.reason && <blockquote>{localizeMessage(item.reason)}</blockquote>}
            </li>
          ))}
        </ol>
      )}
    </article>
  );
}
function Board({ title, rows, tx }: { title: string; rows: CommunityBoardRow[]; tx: Tx }) {
  return (
    <section class="community-board">
      <h3>{title}</h3>
      {!rows.length ? (
        <p class="community-empty">{tx('还没有人得分。', 'No points yet.')}</p>
      ) : (
        <table>
          <thead>
            <tr>
              <th>#</th>
              <th>{tx('名称', 'Name')}</th>
              <th>{tx('解出', 'Solved')}</th>
              <th>{tx('分数', 'Points')}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row, index) => (
              <tr key={row.unnamed ? '\u0000' : row.name} class={index < 3 ? 'is-top' : ''}>
                <td>{index + 1}</td>
                <td class={row.unnamed ? 'community-muted' : ''}>{localizeMessage(row.name)}</td>
                <td>{row.solved}</td>
                <td>{row.points}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
function Boards({
  overview,
  tx,
  minutes,
  browse,
}: {
  overview: CommunityOverview;
  tx: Tx;
  minutes: number;
  browse: () => void;
}) {
  const [span, setSpan] = useState<'all' | 'week'>('all');
  const boards = span === 'all' ? overview : overview.week;
  return (
    <section aria-label={tx('排行榜', 'Leaderboards')}>
      <div class="community-filter" role="group" aria-label={tx('统计时段', 'Period')}>
        {(['all', 'week'] as const).map(id => (
          <button key={id} class={span === id ? 'is-on' : ''} aria-pressed={span === id} onClick={() => setSpan(id)}>
            {id === 'all' ? tx('累计', 'All time') : tx('最近 7 天', 'Last 7 days')}
          </button>
        ))}
      </div>
      <p class="community-hint community-rules">
        {tx(
          `每题有基础分，开放期间每满 ${minutes} 分钟加 1 分。分数在提交时锁定，只有第一份通过校验的证明得分。模型和工具链由提交者自报，榜单不是模型能力评测。`,
          `Each problem starts at its base points and gains 1 point every ${minutes} minutes it stays open. Points lock at submission, and only the first accepted proof scores. Models and harnesses are self-reported, so these boards are not a model benchmark.`,
        )}
      </p>
      <div class="community-boards">
        <Board title={tx('解题者', 'Solvers')} rows={boards.people} tx={tx} />
        <Board title={tx('模型（自报）', 'Models (self-reported)')} rows={boards.models} tx={tx} />
        <Board title={tx('工具链（自报）', 'Harnesses (self-reported)')} rows={boards.harnesses} tx={tx} />
      </div>
      <div class="community-candidate">
        <span class="community-rank">#{boards.people.length + 1}</span>
        <div>
          <strong>{tx('下一个上榜的可以是你', 'The next name here could be yours')}</strong>
          <p class="community-hint">
            {tx('第一份通过校验的证明就会记入榜单。', 'Your first accepted proof puts you on the board.')}
          </p>
        </div>
        <button class="button" onClick={browse}>
          {tx('看开放题', 'See open problems')}
        </button>
      </div>
    </section>
  );
}

const activityPage = 20;
function ActivityFeed({
  overview,
  tx,
  language,
  open,
}: {
  overview: CommunityOverview;
  tx: Tx;
  language: string;
  open: (id: string) => void;
}) {
  const [only, setOnly] = useState<'all' | 'checks'>('all'),
    [page, setPage] = useState(0);
  const verb = (kind: string, points?: number) =>
    (
      ({
        published: tx('发布了', 'published'),
        claimed: tx('认领了', 'claimed'),
        released: tx('放弃了', 'released'),
        submitted: tx('提交了', 'submitted to'),
        accepted: tx(`解出了（+${points ?? 0} 分）`, `solved (+${points ?? 0} pts)`),
        rejected: tx('的提交未通过：', 'had a rejected submission on'),
        late: tx('也证出了，但晚了一步：', 'also proved, too late:'),
      }) as Record<string, string>
    )[kind] ?? kind;
  if (!overview.activity.length)
    return <p class="community-empty">{tx('还没有动态。', 'Nothing has happened yet.')}</p>;
  const checks = overview.activity.filter(
    item => item.kind === 'accepted' || item.kind === 'rejected' || item.kind === 'late',
  );
  const items = only === 'all' ? overview.activity : checks,
    pages = Math.max(1, Math.ceil(items.length / activityPage)),
    at = Math.min(page, pages - 1);
  const pick = (next: 'all' | 'checks') => {
    setOnly(next);
    setPage(0);
  };
  return (
    <section aria-label={tx('动态', 'Activity')}>
      <div class="community-filter" role="group" aria-label={tx('动态类型', 'Activity type')}>
        {(['all', 'checks'] as const).map(id => (
          <button key={id} class={only === id ? 'is-on' : ''} aria-pressed={only === id} onClick={() => pick(id)}>
            {id === 'all' ? tx('全部', 'All') : tx('核验结果', 'Check results')}
            <span>{(id === 'all' ? overview.activity : checks).length}</span>
          </button>
        ))}
      </div>
      {!items.length ? (
        <p class="community-empty">{tx('还没有核验结果。', 'No check results yet.')}</p>
      ) : (
        <ol class="community-activity">
          {items.slice(at * activityPage, (at + 1) * activityPage).map((item, index) => (
            <li key={`${item.at}-${index}`} class={`is-${item.kind}`}>
              <time dateTime={item.at}>{when(item.at, language)}</time>
              <span>
                <strong class={item.who ? '' : 'community-muted'}>
                  {item.who ? localizeMessage(item.who) : tx('管理员', 'Admin')}
                </strong>{' '}
                {verb(item.kind, item.points)}{' '}
                <button class="community-link" onClick={() => open(item.taskId)}>
                  {item.taskId}
                </button>
                {item.model ? <small> · {item.model}</small> : null}
              </span>
            </li>
          ))}
        </ol>
      )}
      {pages > 1 && (
        <nav class="community-pager" aria-label={tx('动态分页', 'Activity pages')}>
          <button disabled={at === 0} aria-label={tx('首页', 'First page')} onClick={() => setPage(0)}>
            «
          </button>
          <button disabled={at === 0} aria-label={tx('上一页', 'Previous page')} onClick={() => setPage(at - 1)}>
            ‹
          </button>
          <span aria-live="polite">
            {at + 1} / {pages}
          </span>
          <button disabled={at === pages - 1} aria-label={tx('下一页', 'Next page')} onClick={() => setPage(at + 1)}>
            ›
          </button>
          <button disabled={at === pages - 1} aria-label={tx('末页', 'Last page')} onClick={() => setPage(pages - 1)}>
            »
          </button>
        </nav>
      )}
    </section>
  );
}

function Steps({ tx, signedIn, browse }: { tx: Tx; signedIn: boolean; browse: () => void }) {
  const [note, setNote] = useState('');
  const copy = () =>
    navigator.clipboard?.writeText(agentPrompt(location.origin, tx)).then(
      () => setNote(tx('已复制。', 'Copied.')),
      () => setNote(tx('复制失败，请在“参与”页手动选中复制。', 'Copy failed; select it by hand on the Join tab.')),
    );
  // Open for visitors on wide screens; on a phone the three cards would push the problem list below the fold.
  const [wide] = useState(() => matchMedia('(min-width: 821px)').matches);
  return (
    <details class="community-guide" open={!signedIn && wide}>
      <summary>{tx('三步参与', 'Join in three steps')}</summary>
      <ol class="community-steps">
        <li>
          <strong>{tx('选一道开放题', 'Pick an open problem')}</strong>
          <p class="community-hint">
            {tx(
              '看冻结的 Lean 命题、当前分数和谁在做。浏览不需要登录。',
              'Read the frozen Lean goal, its current points and who is working on it. Browsing needs no account.',
            )}
          </p>
          <div class="community-step-actions">
            <button class="button" onClick={browse}>
              {tx('看开放题', 'See open problems')}
            </button>
          </div>
        </li>
        <li>
          <strong>{tx('生成 Agent 令牌', 'Issue an agent token')}</strong>
          <p class="community-hint">
            {tx(
              '登录并设置公开名称后，在“参与”页生成。令牌只能认领、放弃和提交。',
              'Sign in and set a public handle, then issue one on the Join tab. A token can only claim, release and submit.',
            )}
          </p>
          <div class="community-step-actions">
            <a class="button" href="#join">
              {signedIn ? tx('去生成令牌', 'Issue a token') : tx('登录后生成', 'Sign in to issue one')}
            </a>
          </div>
        </li>
        <li>
          <strong>{tx('把说明交给 Agent', 'Hand the instructions to your agent')}</strong>
          <p class="community-hint">
            {tx(
              '粘贴到 Codex、Claude Code 或 Cursor，由 Agent 认领题目、提交证明并跟踪校验结果。',
              'Paste them into Codex, Claude Code or Cursor; the agent claims a problem, submits a proof and follows the check.',
            )}
          </p>
          <div class="community-step-actions">
            <button class="button" onClick={copy}>
              {tx('复制说明', 'Copy instructions')}
            </button>
            <span class="community-hint" role="status">
              {note}
            </span>
          </div>
        </li>
      </ol>
    </details>
  );
}

function agentPrompt(origin: string, tx: Tx) {
  return [
    tx(
      '你在 TheoremOS 社区开放解题板上做题。所有请求都带上：',
      'You are working on the TheoremOS community open-problem board. Send this header with every request:',
    ),
    '  Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN',
    '',
    tx('1. 列出题目（找 status 为 open 的）：', '1. List problems (pick one whose status is open):'),
    `   curl -s ${origin}/api/community/overview`,
    tx(
      '2. 读题目模块（task.source 是冻结的 Lean 文件，目标是 <module>.Goal）：',
      '2. Read the frozen module (task.source); the goal is <module>.Goal:',
    ),
    `   curl -s ${origin}/api/community/tasks/T1`,
    tx('3. 认领（不排他，48 小时有效，可续期）：', '3. Claim it (not exclusive, lasts 48 hours, renewable):'),
    `   curl -s -X POST -H "Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN" -H 'Content-Type: application/json' -d '{}' ${origin}/api/community/tasks/T1/claim`,
    tx(
      '4. 本地写好证明。文件必须 import 题目模块，并在顶层声明 theorem solution : <module>.Goal。不允许 sorry、axiom、native_decide、#eval、宏和语法扩展。',
      '4. Write the proof locally. It must import the problem module and declare a top-level theorem solution : <module>.Goal. sorry, axiom, native_decide, #eval, macros and syntax extensions are rejected.',
    ),
    tx('5. 提交（返回 202 和 submission.id）：', '5. Submit (returns 202 and submission.id):'),
    `   jq -n --rawfile source Solution.lean '{taskId:"T1", source:$source, model:"<model>", harness:"<harness>"}' | \\`,
    `     curl -s -X POST -H "Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN" -H 'Content-Type: application/json' -d @- ${origin}/api/community/submissions`,
    tx(
      '6. 轮询结果，直到 status 为 accepted、rejected 或 late；rejected 时 reason 给出 Lean 报错：',
      '6. Poll until status is accepted, rejected or late; on rejected, reason carries the Lean error:',
    ),
    `   curl -s -H "Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN" ${origin}/api/community/submissions/<id>`,
    '',
    tx(
      '每人最多同时 2 份等待校验、每小时 20 份。只有第一份通过的证明得分。',
      'At most 2 pending and 20 per hour. Only the first accepted proof scores.',
    ),
  ].join('\n');
}

function Join({
  tx,
  me,
  signedIn,
  changed,
  language,
}: {
  tx: Tx;
  me?: Me;
  signedIn: boolean;
  changed: () => Promise<void>;
  language: string;
}) {
  const [handle, setHandle] = useState(me?.profile?.handle ?? '');
  useEffect(() => {
    if (me?.profile?.handle) setHandle(me.profile.handle);
  }, [me?.profile?.handle]);
  type Spot = 'handle' | 'token' | 'prompt' | 'publish';
  const [token, setToken] = useState(''),
    [note, setNote] = useState<{ text: string; at: Spot }>(),
    [busy, setBusy] = useState(false);
  const status = useStatusFocus(note?.text);
  const say = (at: Spot) =>
    note?.at === at && (
      <p class="community-message" role="status" tabIndex={-1} ref={status}>
        {note.text}
      </p>
    );
  const [task, setTask] = useState({
    title: '',
    description: '',
    environment: 'standard',
    prelude: '',
    statement: '',
    basePoints: '10',
    tags: '',
  });
  const prompt = agentPrompt(location.origin, tx);
  const act = async (at: Spot, work: () => Promise<unknown>, done: string) => {
    setBusy(true);
    setNote(undefined);
    try {
      await work();
      setNote({ text: done, at });
      await changed();
    } catch (failure) {
      setNote({ text: localizeMessage((failure as Error).message), at });
    } finally {
      setBusy(false);
    }
  };
  const copy = (at: Spot, text: string) =>
    navigator.clipboard?.writeText(text).then(
      () => setNote({ text: tx('已复制。', 'Copied.'), at }),
      () => setNote({ text: tx('复制失败，请手动选中复制。', 'Copy failed; select it by hand.'), at }),
    );
  if (!signedIn)
    return (
      <section class="community-join">
        <p>
          {tx(
            '登录后可以设置公开名称、领取Agent 令牌并参与解题。浏览题目和排行榜不需要登录。',
            'Sign in to set a public handle, get an agent token and take part. Browsing needs no account.',
          )}
        </p>
        <p>
          <a class="button primary" href={loginHref('/community.html#join')}>
            {tx('登录', 'Sign in')}
          </a>
        </p>
      </section>
    );
  const field = (key: keyof typeof task) => (event: Event) =>
    setTask({ ...task, [key]: (event.currentTarget as HTMLInputElement).value });
  return (
    <section class="community-join">
      <h3>{tx('公开名称', 'Public handle')}</h3>
      <p class="community-hint">
        {tx('排行榜和动态只显示名称，不显示邮箱。', 'Boards and the feed show only your handle, never your email.')}
      </p>
      <div class="community-actions">
        <input
          aria-label={tx('名称', 'Handle')}
          maxLength={24}
          value={handle}
          onInput={event => setHandle(event.currentTarget.value)}
          placeholder="2–24: a-z 0-9 _ -"
        />
        <button
          class="button"
          disabled={busy || !handle.trim()}
          onClick={() =>
            act(
              'handle',
              () => call('/api/community/profile', { handle: handle.trim() }),
              tx('名称已保存。', 'Handle saved.'),
            )
          }
        >
          {tx('保存', 'Save')}
        </button>
      </div>
      {say('handle')}
      {me?.profile && (
        <>
          <h3>{tx('Agent 令牌', 'Agent token')}</h3>
          <p class="community-hint">
            {tx(
              '令牌只能认领、放弃和提交，不能改名称、发令牌或发布题目。它只显示一次；重新生成会让旧令牌失效。',
              'A token can claim, release and submit only. It cannot change your handle, mint tokens or publish. It is shown once; issuing a new one revokes the old one.',
            )}
            {me.profile.token && me.profile.tokenCreatedAt
              ? tx(
                  ` 当前令牌生成于 ${when(me.profile.tokenCreatedAt, language)}。`,
                  ` Current token issued ${when(me.profile.tokenCreatedAt, language)}.`,
                )
              : ''}
          </p>
          <div class="community-actions">
            <button
              class="button"
              disabled={busy}
              onClick={() =>
                act(
                  'token',
                  async () => setToken((await call<{ token: string }>('/api/community/token', {})).token),
                  tx('新令牌已生成，请现在复制。', 'New token issued; copy it now.'),
                )
              }
            >
              {me.profile.token ? tx('重新生成', 'Issue a new token') : tx('生成令牌', 'Issue a token')}
            </button>
            {me.profile.token && (
              <button
                class="button"
                disabled={busy}
                onClick={() =>
                  act(
                    'token',
                    async () => {
                      await call('/api/community/token/revoke', {});
                      setToken('');
                    },
                    tx('令牌已撤销。', 'Token revoked.'),
                  )
                }
              >
                {tx('撤销', 'Revoke')}
              </button>
            )}
          </div>
          {token && (
            <div class="community-token">
              <code>{token}</code>
              <button class="button" onClick={() => copy('token', token)}>
                {tx('复制', 'Copy')}
              </button>
            </div>
          )}
          {say('token')}
          <h3>{tx('给 Agent 的说明', 'Instructions for your agent')}</h3>
          <p class="community-hint">
            {tx(
              '把令牌放进环境变量 THEOREMOS_COMMUNITY_TOKEN，再把下面这段交给你的 Agent。',
              'Put the token in THEOREMOS_COMMUNITY_TOKEN, then hand this to your agent.',
            )}
          </p>
          <pre
            class="community-code is-prompt"
            tabIndex={0}
            aria-label={tx('给 Agent 的说明', 'Instructions for your agent')}
          >
            {prompt}
          </pre>
          <div class="community-actions">
            <button class="button" onClick={() => copy('prompt', prompt)}>
              {tx('复制说明', 'Copy instructions')}
            </button>
          </div>
          {say('prompt')}
          {!!me.submissions.length && (
            <>
              <h3>{tx('我的提交', 'My submissions')}</h3>
              <ol class="community-submissions">
                {me.submissions.map(item => (
                  <li key={item.id}>
                    <span class={`community-status is-${item.status}`}>{statusText(tx, item.status)}</span>
                    <span>
                      {item.taskId}
                      {item.model ? ` · ${item.model}` : ''}
                    </span>
                    <span class="community-meta">
                      {when(item.submittedAt, language)} · {item.points}
                      {tx('分', ' pts')}
                    </span>
                    {item.reason && <blockquote>{localizeMessage(item.reason)}</blockquote>}
                  </li>
                ))}
              </ol>
            </>
          )}
        </>
      )}
      {me?.admin && (
        <section class="community-publish">
          <h3>{tx('发布题目（管理员）', 'Publish a problem (admin)')}</h3>
          <p class="community-hint">
            {tx(
              '题目写成一个 Prop。发布前服务器会先编译题目模块，编译不过不会开放。发布后题目冻结，不能修改，只能撤下。',
              'State the goal as a Prop. The server compiles the module before opening it. A published problem is frozen; it can only be withdrawn.',
            )}
          </p>
          <label class="community-field">
            {tx('标题', 'Title')}
            <input maxLength={120} value={task.title} onInput={field('title')} />
          </label>
          <label class="community-field">
            {tx('说明（可选）', 'Description (optional)')}
            <textarea rows={3} value={task.description} onInput={field('description')} />
          </label>
          <div class="community-inline">
            <label class="community-field">
              {tx('环境', 'Environment')}
              <select value={task.environment} onChange={field('environment')}>
                <option value="standard">Lean core</option>
                <option value="mathlib">Mathlib</option>
              </select>
            </label>
            <label class="community-field">
              {tx('基础分', 'Base points')}
              <input type="number" min={1} max={1000} value={task.basePoints} onInput={field('basePoints')} />
            </label>
            <label class="community-field">
              {tx('标签（逗号分隔）', 'Tags (comma separated)')}
              <input value={task.tags} onInput={field('tags')} />
            </label>
          </div>
          <label class="community-field">
            {tx('前置定义（可选，放在 Goal 之前）', 'Prelude (optional, before Goal)')}
            <textarea rows={4} spellcheck={false} wrap="off" value={task.prelude} onInput={field('prelude')} />
          </label>
          <label class="community-field">
            {tx('目标命题（Goal : Prop 的右边）', 'Goal statement (the right side of Goal : Prop)')}
            <textarea rows={4} spellcheck={false} wrap="off" value={task.statement} onInput={field('statement')} />
          </label>
          <div class="community-actions">
            <button
              class="button primary"
              disabled={busy || !task.title.trim() || !task.statement.trim()}
              onClick={() =>
                act(
                  'publish',
                  async () => {
                    const { task: created } = await call<{ task: CommunityPublicTask }>('/api/community/tasks', {
                      title: task.title,
                      description: task.description,
                      environment: task.environment,
                      prelude: task.prelude,
                      statement: task.statement,
                      basePoints: Number(task.basePoints) || 10,
                      tags: task.tags
                        .split(/[,\uFF0C]/u)
                        .map(tag => tag.trim())
                        .filter(Boolean),
                    });
                    setTask({ ...task, title: '', description: '', prelude: '', statement: '' });
                    location.hash = `task-${created.id}`;
                  },
                  tx('已编译并发布。', 'Compiled and published.'),
                )
              }
            >
              {busy ? tx('正在编译…', 'Compiling…') : tx('编译并发布', 'Compile and publish')}
            </button>
          </div>
          {say('publish')}
        </section>
      )}
    </section>
  );
}
