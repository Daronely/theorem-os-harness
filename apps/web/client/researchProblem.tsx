import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { locale } from '../i18n';
import type { ResearchUsageLedger } from '../researchWorkspaceTypes';
import type { ResearchProblem } from '../researchProblemTypes';
import type { ResearchFeedback, ResearchFeedbackTarget } from '../researchProjectTypes';
import { Rich, RichProse } from './richText';
import { SolutionRouteGraph } from './ui/SolutionRouteGraph';
import { ProblemComparison, problemSolutionRoute } from './researchProblemRoutes';
import {
  base,
  enc,
  Empty,
  ErrorBox,
  Panel,
  stamp,
  tx,
  useResource,
  type Item,
  type ResearchContext,
} from './researchShared';
import { webDraftOwner } from './ownedDrafts';
import { FeedbackWorkspace, type FeedbackFocus } from './researchFeedback';
import { CollaborationIssues } from './collaborationFlow';
import { Discussion } from './researchTheorems';
import { BriefPreview } from './researchBriefPreview';
import { formatTokens } from '../presentation';
import { ProblemAttention, ProblemDecisionEvidence } from './researchProblemEvidenceView';
import { problemTaskOwners } from './researchProblemModel';
import { ProblemOrganization } from './researchPersonal';
import { ResearchProblemBudget } from './researchBudget';
import { ResearchJourneyView } from './researchJourney';
import { ResearchJourneyTaskSource } from './researchJourneySource';
import { ResearchChangesSinceRead } from './researchChangesSinceRead';
import { ResearchInlineActions } from './researchInlineActions';
import { ProjectFromProblem } from './researchProjectStart';
import { ResearchOutcomeDelivery } from './researchOutcomeDelivery';
import { LibraryTrialHistory } from './researchLibraryTrialHistory';
import { ProblemStages } from './researchStageReference';
import { ProblemRunStatus } from './researchRunStatus';
import { ResearchCheckDetails } from './researchCheckDetails';
import { ResearchEvolutionPicker } from './researchEvolution';
import type { ResearchJourneyEvolution, ResearchObservationRef } from '../researchJourneyTypes';

type Tab = 'overview' | 'route' | 'discussion' | 'compare' | 'stages' | 'outcomes' | 'brief';
type Selection = Record<
  | 'run'
  | 'project'
  | 'task'
  | 'taskVersion'
  | 'commit'
  | 'compare'
  | 'decision'
  | 'version'
  | 'feedback'
  | 'snapshot'
  | 'changeRecord'
  | 'annotation'
  | 'accountDraft'
  | 'draftVersion'
  | 'at'
  | 'atState',
  string
> & { tab: Tab; map: 'attempt' | 'global' };
type ProblemNavigation = {
  mount_sections(root: HTMLElement): void;
  unmount_sections(): void;
  update(changes: Partial<Selection>, push: boolean): void;
  choose_attempt(run: string, project?: string): void;
  choose_moment(sequence: string, digest: string): void;
  select_task(id: string, version: string, commit: string, run?: string, project?: string): void;
  restore(owner: string, ledger: ResearchUsageLedger): void;
  remember(owner: string): void;
  free(): void;
};
type NavigationRuntime = {
  read_problem_address(): Selection;
  ProblemNavigation: new (language: string, change: (address: Selection) => void) => ProblemNavigation;
};

let navigationRuntime: NavigationRuntime;
export function setProblemNavigation(runtime: NavigationRuntime) {
  navigationRuntime = runtime;
}

export function ProblemPage({ context }: { context: ResearchContext }) {
  const [selection, setSelection] = useState(() => navigationRuntime.read_problem_address());
  const navigation = useRef<ProblemNavigation>();
  const sections = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const view = new navigationRuntime.ProblemNavigation(locale, setSelection);
    navigation.current = view;
    return () => {
      navigation.current = undefined;
      view.free();
    };
  }, []);
  const ledger = useResource<ResearchUsageLedger>(
    context.session.authenticated ? `${base}/workspace/usage` : undefined,
  );
  const endpoint =
    selection.run && context.session.authenticated
      ? `${base}/workspace/problem/${enc(selection.run)}${selection.project ? `?project=${enc(selection.project)}` : ''}`
      : undefined;
  useResource(
    endpoint
      ? `${base}/workspace/problem/${enc(selection.run)}/changes${selection.project ? `?project=${enc(selection.project)}` : ''}`
      : undefined,
  );
  const resource = useResource<Item<ResearchProblem>>(endpoint, 15_000),
    problem = resource.data?.item;
  const historical = ['route', 'discussion'].includes(selection.tab) && Boolean(selection.at || selection.atState);
  const observation = historical ? { sequence: Number(selection.at), stateDigest: selection.atState } : undefined;
  const evolutionQuery = new URLSearchParams({
    ...(selection.project ? { project: selection.project } : {}),
    ...(historical ? { at: selection.at, atState: selection.atState } : {}),
  });
  const evolution = useResource<Item<ResearchJourneyEvolution>>(
    endpoint && (selection.tab === 'route' || historical)
      ? `${base}/workspace/problem/${enc(selection.run)}/journey/evolution?${evolutionQuery}`
      : undefined,
    historical ? 0 : 15_000,
  );
  const frozen = historical ? evolution.data?.item.selected : undefined;
  const routeBrief = historical ? frozen?.brief : problem?.brief;
  const routeProblem =
    problem && routeBrief
      ? { ...problem, brief: routeBrief, ...(observation ? { observationRef: observation } : {}) }
      : undefined;
  const [focus, setFocus] = useState<FeedbackFocus>(),
    [issue, setIssue] = useState<{
      target?: ResearchFeedbackTarget;
      sourceFeedbackId?: string;
      statementVersionId?: string;
      serial: number;
    }>();
  const [sourceKey, setSourceKey] = useState('');
  const [checkId, setCheckId] = useState(''),
    [approvalRequest, setApprovalRequest] = useState(0);
  const [routeFocus, setRouteFocus] = useState<{ token: string; node: string }>();
  const owner = webDraftOwner(context.web);
  const navigate = (next: Partial<Selection>, push = true) => navigation.current?.update(next, push);
  useLayoutEffect(() => {
    const view = navigation.current;
    if (!view || !sections.current) return;
    view.mount_sections(sections.current);
    return () => {
      if (navigation.current === view) view.unmount_sections();
    };
  }, [Boolean(problem)]);
  useEffect(() => {
    if (ledger.data) navigation.current?.restore(owner, ledger.data);
  }, [ledger.data, owner]);
  useEffect(() => {
    if (problem) navigation.current?.remember(owner);
  }, [problem?.key, selection, owner]);
  useEffect(() => {
    if (problem && selection.feedback && selection.tab === 'discussion')
      setFocus(previous => ({ id: selection.feedback, request: (previous?.request ?? 0) + 1 }));
  }, [problem?.key, selection.feedback, selection.tab]);
  useEffect(() => {
    if (approvalRequest && selection.tab === 'route' && selection.map === 'attempt') {
      const button = document.querySelector<HTMLButtonElement>('[data-inline-open]');
      if (button) {
        button.click();
        setApprovalRequest(0);
      }
    }
  }, [approvalRequest, selection.tab, selection.map, problem?.key]);
  const decision = routeBrief?.decisions.find(item => item.id === selection.decision);
  const selected = routeBrief?.tasks.find(
    task =>
      task.id === selection.task &&
      (!selection.taskVersion || task.version === selection.taskVersion) &&
      (!selection.commit || task.commit === selection.commit),
  );
  const discussionBinding = problem?.project?.runs.find(binding => binding.runId === selection.run);
  const discussionContext =
    selected && discussionBinding && routeProblem?.observationRef
      ? {
          runId: selection.run,
          statementVersionId: discussionBinding.statementVersionId,
          observationRef: routeProblem.observationRef,
          taskRef: { id: selected.id, version: selected.version },
          taskTitle: (selected.objective || selected.title || selected.id).slice(0, 1000),
          ...(selected.commit ? { commit: selected.commit } : {}),
        }
      : undefined;
  const savedTaskHref =
    problem && selection.task
      ? (() => {
          const link = new URL(problem.brief.runHref, location.href);
          link.searchParams.set('task', selection.task);
          link.searchParams.set('view', 'source');
          if (selection.taskVersion) link.searchParams.set('taskVersion', selection.taskVersion);
          if (selection.commit) link.searchParams.set('commit', selection.commit);
          return link.pathname + link.search;
        })()
      : undefined;
  const selectTask = (id: string, node = `task:${id}`) => {
    const task = routeBrief?.tasks.find(task => task.id === id);
    if (task) {
      setRouteFocus({ token: `${selection.run}:${task.id}:${task.version}`, node });
      setCheckId(node.startsWith('check:') ? node.slice(6) : '');
      navigation.current?.select_task(id, task.version, task.commit ?? '');
    }
  };
  const runChoice = (run: string, project?: string) => {
    setFocus(undefined);
    setIssue(undefined);
    setCheckId('');
    setSourceKey('');
    navigation.current?.choose_attempt(run, project);
  };
  const chooseMoment = (moment?: ResearchObservationRef) => {
    setCheckId('');
    setSourceKey('');
    setRouteFocus(undefined);
    navigation.current?.choose_moment(moment ? String(moment.sequence) : '', moment?.stateDigest ?? '');
  };
  const reviewPlan = () => {
    navigate({ tab: 'route', map: 'attempt', at: '', atState: '', task: '', taskVersion: '', commit: '' });
    setApprovalRequest(value => value + 1);
  };
  const openIssue = (feedback?: ResearchFeedback) => {
    const binding = problem?.project?.runs.find(run => run.runId === selection.run);
    const target =
      feedback?.target ??
      (selected && binding && problem?.observationRef
        ? {
            runId: selection.run,
            statementVersionId: binding.statementVersionId,
            observationRef: problem.observationRef,
            taskRef: { id: selected.id, version: selected.version },
          }
        : undefined);
    setIssue(previous => ({
      target,
      sourceFeedbackId: feedback?.id,
      statementVersionId: feedback?.statementVersionId,
      serial: (previous?.serial ?? 0) + 1,
    }));
  };
  const revealFeedback = (id: string) => setFocus(previous => ({ id, request: (previous?.request ?? 0) + 1 }));
  const projectCreated = (project: string) => {
    navigate({ project });
    resource.refresh();
    ledger.refresh();
  };
  if (!context.session.authenticated)
    return (
      <Panel title={tx('登录后继续这道题', 'Sign in to continue this problem')}>
        <a
          class="button"
          href={`login.html?${new URLSearchParams({ returnTo: 'problem', ...selection, lang: locale })}`}
        >
          {tx('登录', 'Sign in')}
        </a>
      </Panel>
    );
  return (
    <div class="problem-page" data-problem-page>
      <header class="problem-heading">
        <div>
          <p class="research-eyebrow">TheoremOS</p>
          <h1>{problem ? <Rich text={problem.brief.title} /> : tx('题目工作区', 'Problem workspace')}</h1>
        </div>
        <a class="button" href="./">
          {tx('开始另一道题', 'Start another problem')}
        </a>
      </header>
      <ErrorBox message={resource.error || ledger.error} />
      {resource.error && (
        <button class="button" type="button" onClick={resource.refresh}>
          {tx('重新读取', 'Try again')}
        </button>
      )}
      {resource.loading && <p role="status">{tx('正在整理这道题的研究记录…', 'Loading this problem’s research…')}</p>}
      {!selection.run && !ledger.loading && (
        <Panel title={tx('选择一道题', 'Choose a problem')}>
          <Empty>
            {tx(
              '开始研究后，这里会将路线、讨论和成果放在一起。',
              'Start a research run to bring its route, discussion and outcomes together here.',
            )}
          </Empty>
        </Panel>
      )}
      {problem && (
        <>
          <section class="problem-context" aria-label={tx('当前研究上下文', 'Current research context')}>
            <label>
              {tx('当前尝试', 'Current attempt')}
              <select data-problem-run value={selection.run} onChange={event => runChoice(event.currentTarget.value)}>
                {problem.brief.attempts.map(attempt => (
                  <option key={attempt.id} value={attempt.id}>
                    {attempt.title} · {stamp(attempt.createdAt)}
                  </option>
                ))}
              </select>
            </label>
            <div>
              <span>{tx('当前任务', 'Current task')}</span>
              <strong>
                {selected ? (
                  <Rich text={selected.title} />
                ) : selection.task ? (
                  tx('此尝试没有这一节点版本', 'This node version is absent from this attempt')
                ) : (
                  tx('整道题', 'Whole problem')
                )}
              </strong>
              {selected && <code title={selected.version}>{selected.version.slice(0, 12)}</code>}
            </div>
            <a class="text-button" href={selected?.href ?? problem.brief.runHref}>
              {selected
                ? selected.commit
                  ? tx('打开此版本源码', 'Open this source version')
                  : tx('打开任务记录', 'Open task record')
                : tx('进入研究操作', 'Open research controls')}{' '}
              ↗
            </a>
          </section>
          <nav class="problem-tabs" ref={sections} />
          <div class="problem-content">
            {selection.task && !selected && (
              <p class="research-status" role="status">
                {tx(
                  '选中的任务或源码版本已不在当前路线中。',
                  'The selected task or source version is no longer in the current route.',
                )}{' '}
                {savedTaskHref && <a href={savedTaskHref}>{tx('查看所选版本', 'Open the selected version')}</a>} ·{' '}
                <button
                  type="button"
                  class="text-button"
                  onClick={() => navigate({ task: '', taskVersion: '', commit: '' }, false)}
                >
                  {tx('回到当前整条路线', 'Return to the current route')}
                </button>
              </p>
            )}
            {selection.tab === 'overview' && (
              <>
                <ProblemRunStatus
                  problem={problem}
                  openRoute={() => navigate({ tab: 'route' })}
                  reviewPlan={reviewPlan}
                />
                <Panel title={tx('现在卡在哪里，下一步由谁处理', 'Blockers, responsibility and next steps')}>
                  <ProblemAttention
                    key={`${problem.key}:${problem.brief.selectedRunId}`}
                    problem={problem}
                    selfId={context.session.researcherId ?? undefined}
                    onTask={task =>
                      navigate({ tab: 'route', task: task.id, taskVersion: task.version, commit: task.commit ?? '' })
                    }
                    onFeedback={(id, task) => {
                      navigate({
                        tab: 'discussion',
                        feedback: id,
                        task: task?.id ?? '',
                        taskVersion: task?.version ?? '',
                        commit: task?.commit ?? '',
                      });
                      revealFeedback(id);
                    }}
                  />
                </Panel>
                <Panel title={tx('这道题研究到哪里了', 'Where the research stands')}>
                  <RichProse text={problem.brief.statement} />
                  <div class="problem-summary">
                    <p>
                      {problem.brief.accepted
                        ? tx('Lean 陈述证明通过', 'Lean statement accepted')
                        : tx('原题尚未通过独立验收', 'The problem has not passed independent acceptance')}
                    </p>
                    <p>
                      {problem.brief.attempts.length} {tx('次尝试', 'attempts')} · {problem.brief.tasks.length}{' '}
                      {tx('个任务', 'tasks')} · {formatTokens(problem.brief.usage.knownTokens)} Token
                    </p>
                  </div>
                  {problem.brief.tasks.length > 0 && (
                    <div class="research-actions">
                      <button class="button" type="button" onClick={() => navigate({ tab: 'route' })}>
                        {tx('阅读证明路线', 'Read the proof route')}
                      </button>
                    </div>
                  )}
                </Panel>
                {problem.stages.length > 0 && (
                  <Panel title={tx('最近一次人工总结', 'Latest human conclusion')}>
                    <ProblemStages problem={problem} context={context} refresh={resource.refresh} latestOnly />
                    <button class="text-button" type="button" onClick={() => navigate({ tab: 'stages' })}>
                      {tx('查看历次阶段结论', 'View all stage conclusions')}
                    </button>
                  </Panel>
                )}
                <ResearchChangesSinceRead
                  key={`${problem.key}:${selection.run}`}
                  runId={selection.run}
                  projectId={problem.project?.id}
                />
                <ResearchOutcomeDelivery
                  problem={problem}
                  context={context}
                  onBrief={() => navigate({ tab: 'brief' })}
                />
                <ProblemOrganization problem={problem} context={context} />
                <ProjectFromProblem problem={problem} onCreated={projectCreated} />
              </>
            )}
            {selection.tab === 'route' && (
              <section class="problem-route-workspace" data-problem-route-workspace>
                <details
                  class="problem-route-history"
                  data-problem-route-history
                  open={historical || selection.map === 'global'}
                >
                  <summary>
                    {historical
                      ? tx('正在阅读历史记录', 'Reading a historical record')
                      : selection.map === 'global'
                        ? tx('正在查看历次尝试', 'Viewing research attempts')
                        : tx('查看历史记录', 'View history')}
                  </summary>
                  <ResearchEvolutionPicker
                    data={evolution.data?.item}
                    error={evolution.error}
                    loading={evolution.loading}
                    selected={observation}
                    choose={chooseMoment}
                    refresh={evolution.refresh}
                  />
                  <div class="problem-map-switch" role="group" aria-label={tx('路线视图', 'Route view')}>
                    <button
                      type="button"
                      data-problem-map="attempt"
                      aria-pressed={selection.map === 'attempt'}
                      onClick={() => navigate({ map: 'attempt' })}
                    >
                      {tx('当前尝试', 'Current attempt')}
                    </button>
                    <button
                      type="button"
                      data-problem-map="global"
                      aria-pressed={selection.map === 'global'}
                      onClick={() => navigate({ map: 'global' })}
                    >
                      {tx('全局轨迹', 'Research journey')}
                    </button>
                  </div>
                </details>
                {historical && !frozen && (
                  <p role="status">
                    {evolution.error
                      ? tx(
                          '所选保存时点暂时无法读取，请重试或回到当前记录。',
                          'The selected saved moment could not be read. Retry or return to the current record.',
                        )
                      : tx('正在读取所选保存时点…', 'Loading the selected saved moment…')}{' '}
                    <button type="button" class="text-button" onClick={() => chooseMoment()}>
                      {tx('回到当前记录', 'Return to the current record')}
                    </button>
                  </p>
                )}
                {routeBrief &&
                  routeProblem &&
                  (selection.map === 'global' ? (
                    <ResearchJourneyView
                      runId={selection.run}
                      projectId={problem.project?.id}
                      focusedTask={selected}
                      frozen={frozen}
                      onAttemptSelection={({ runId, projectId }) => {
                        if (runId !== selection.run) runChoice(runId, projectId ?? '');
                      }}
                      onTaskSelection={({ runId, projectId, task }) =>
                        navigation.current?.select_task(
                          task.id,
                          task.version,
                          task.commit ?? '',
                          runId,
                          projectId ?? '',
                        )
                      }
                    />
                  ) : (
                    <Panel title={tx('当前尝试的证明路线', 'Proof route for the current attempt')}>
                      {routeBrief.decisions.length > 0 && (
                        <div class="problem-decision-nav" data-problem-decision-nav>
                          <h3>{tx('人工决定', 'Human decisions')}</h3>
                          {routeBrief.decisions.map(item => (
                            <button
                              type="button"
                              key={item.id}
                              data-problem-select-decision={item.id}
                              aria-pressed={selection.decision === item.id}
                              onClick={() => navigate({ decision: item.id, task: '', taskVersion: '', commit: '' })}
                            >
                              {item.kind === 'plan-edit' ? (
                                tx('修改计划', 'Plan edit')
                              ) : item.kind === 'plan-approval' ? (
                                tx('批准计划', 'Plan approval')
                              ) : (
                                <Rich text={item.text} />
                              )}
                            </button>
                          ))}
                        </div>
                      )}
                      <div data-problem-route-decision={decision?.id ?? ''}>
                        <SolutionRouteGraph
                          model={{
                            ...problemSolutionRoute(routeBrief, locale),
                            id: `problem:${selection.run}:${selection.atState || 'live'}`,
                            initial: selected
                              ? `task:${selected.id}`
                              : decision
                                ? `decision:${decision.id}`
                                : 'problem',
                          }}
                          selection={
                            selected && routeFocus?.token === `${selection.run}:${selected.id}:${selected.version}`
                              ? routeFocus.node
                              : selected
                                ? `task:${selected.id}`
                                : decision
                                  ? `decision:${decision.id}`
                                  : 'problem'
                          }
                          onSelect={id => {
                            if (id.startsWith('task:')) selectTask(id.slice(5));
                            else if (id.startsWith('check:')) {
                              const task = routeBrief.tasks.find(item =>
                                item.checks.some(check => `check:${check.id}` === id),
                              );
                              if (task) selectTask(task.id, id);
                            } else if (id.startsWith('decision:'))
                              navigate({ decision: id.slice(9), task: '', taskVersion: '', commit: '' }, false);
                            else navigate({ task: '', taskVersion: '', commit: '' }, false);
                          }}
                          onOpen={id => {
                            const task = routeBrief.tasks.find(item => item.id === id);
                            if (task) {
                              selectTask(id);
                              setSourceKey(`${selection.run}:${task.id}:${task.version}`);
                            }
                          }}
                        />
                      </div>
                      {selection.decision && !decision && (
                        <p role="status">
                          {tx(
                            '当前记录中没有所选人工决定。',
                            'The selected human decision is absent from this record.',
                          )}
                        </p>
                      )}
                      {decision && (
                        <ProblemDecisionEvidence decision={decision} problem={routeProblem} onTask={selectTask} />
                      )}
                      {selected && (
                        <p class="problem-responsibility" data-problem-task-owners>
                          {tx('当前负责', 'Recorded responsibility')}:{' '}
                          {(historical
                            ? selected.agents?.map(agent => [agent.role, agent.id].filter(Boolean).join(' · '))
                            : problemTaskOwners(problem, selected).map(owner => owner.name)
                          )?.join(' · ') || tx('尚未记录', 'Not assigned in this record')}
                        </p>
                      )}
                      {selected && (
                        <div class="research-actions">
                          {selected.commit ? (
                            <button
                              class="button"
                              type="button"
                              data-problem-open-source
                              onClick={() => setSourceKey(`${selection.run}:${selected.id}:${selected.version}`)}
                            >
                              {tx('查看此版本源码', 'Open this source version')}
                            </button>
                          ) : (
                            <a class="button" href={selected.href}>
                              {tx('打开任务记录', 'Open task record')}
                            </a>
                          )}
                          <button
                            class="button"
                            type="button"
                            onClick={() =>
                              navigate({
                                tab: 'discussion',
                                ...(routeProblem.observationRef
                                  ? {
                                      at: String(routeProblem.observationRef.sequence),
                                      atState: routeProblem.observationRef.stateDigest,
                                    }
                                  : {}),
                              })
                            }
                          >
                            {tx('讨论这一步', 'Discuss this step')}
                          </button>
                          {['lemma', 'goal'].includes(selected.kind) && selected.commit && (
                            <a
                              class="button"
                              href={`library.html?${new URLSearchParams({ run: selection.run, ...(problem.project ? { project: problem.project.id } : {}), task: selected.id, taskVersion: selected.version, commit: selected.commit })}`}
                            >
                              {tx('为这一步寻找可用引理', 'Find a lemma for this step')}
                            </a>
                          )}
                        </div>
                      )}
                      {selected && sourceKey === `${selection.run}:${selected.id}:${selected.version}` && (
                        <ResearchJourneyTaskSource
                          runId={selection.run}
                          projectId={problem.project?.id}
                          task={selected}
                          observation={observation}
                          close={() => setSourceKey('')}
                        />
                      )}
                      {selected && selected.checks.length > 0 && (
                        <div class="research-actions">
                          {selected.checks.map(check => (
                            <button
                              class="button"
                              type="button"
                              key={check.id}
                              data-problem-open-check={check.id}
                              aria-pressed={checkId === check.id}
                              onClick={() => setCheckId(check.id)}
                            >
                              {check.passed
                                ? tx('查看通过检查的证据', 'Read passing check evidence')
                                : tx('查看检查失败原因', 'Read why this check failed')}
                            </button>
                          ))}
                        </div>
                      )}
                      {selected?.checks.some(check => check.id === checkId) && (
                        <ResearchCheckDetails
                          key={`${checkId}:${selection.atState}`}
                          runId={selection.run}
                          projectId={problem.project?.id}
                          checkId={checkId}
                          observation={observation}
                          close={() => setCheckId('')}
                        />
                      )}
                      {historical ? (
                        <button type="button" class="button" onClick={() => chooseMoment()}>
                          {tx('回到当前版本参与研究', 'Return to the current version to participate')}
                        </button>
                      ) : (
                        <ResearchInlineActions
                          key={`${selection.run}:${selected?.id ?? ''}:${selected?.version ?? ''}`}
                          problem={problem}
                          task={selected}
                          context={context}
                          refresh={resource.refresh}
                          focusAnnotationId={selection.annotation || undefined}
                          onTask={(target, task) =>
                            navigate({
                              run: target.runId,
                              tab: 'route',
                              task: task.id,
                              taskVersion: task.version,
                              commit: '',
                            })
                          }
                        />
                      )}
                    </Panel>
                  ))}
              </section>
            )}
            {selection.tab === 'compare' && (
              <ProblemComparison
                problem={problem}
                run={selection.run}
                comparison={selection.compare}
                task={selection.task}
                choose={id => navigate({ compare: id })}
                onTask={selectTask}
              />
            )}
            {selection.tab === 'discussion' && (
              <>
                <Panel title={tx('与这道题有关的对话', 'Conversations about this problem')}>
                  {problem.conversations.map(conversation => (
                    <details key={conversation.id}>
                      <summary>
                        <Rich text={conversation.title} /> · {stamp(conversation.updatedAt)}
                      </summary>
                      {conversation.messages.map(message => (
                        <article class="problem-message" key={message.id}>
                          <p>
                            {message.role === 'user' ? tx('你', 'You') : 'TheoremOS'} ·{' '}
                            <a href={message.href}>{tx('回到对话', 'Open conversation')}</a>
                          </p>
                          <RichProse text={message.text} />
                        </article>
                      ))}
                    </details>
                  ))}
                  {!problem.conversations.length && (
                    <Empty>
                      {tx(
                        '当前账号没有关联这道题的对话。',
                        'This account has no conversation attached to this problem.',
                      )}
                    </Empty>
                  )}
                </Panel>
                {problem.project ? (
                  <Panel title={tx('协作讨论与决议', 'Collaboration and decisions')}>
                    <FeedbackWorkspace
                      project={problem.project}
                      selfId={context.session.researcherId ?? ''}
                      runId={selection.run}
                      task={
                        selected
                          ? { runId: selection.run, taskId: selected.id, taskVersion: selected.version }
                          : undefined
                      }
                      initialScope={selection.task ? 'task' : 'all'}
                      refresh={resource.refresh}
                      browseTask={0}
                      focus={focus}
                      focusAnnotationId={selection.annotation || undefined}
                      onRevealFeedback={revealFeedback}
                      onOpenIssue={openIssue}
                      onOpenTask={(target, task) =>
                        navigate({
                          run: target.runId,
                          tab: 'route',
                          task: task.id,
                          taskVersion: task.version,
                          commit: '',
                          at: '',
                          atState: '',
                        })
                      }
                      onOpenStatement={() => navigate({ tab: 'overview' })}
                    >
                      {problem.project.permissions.discuss && (!selection.task || discussionContext) && (
                        <Discussion
                          project={problem.project}
                          selfId={context.session.researcherId ?? ''}
                          context={discussionContext}
                          version={problem.project.versions.find(
                            version =>
                              version.id ===
                              problem.project!.runs.find(run => run.runId === selection.run)?.statementVersionId,
                          )}
                          refresh={resource.refresh}
                        />
                      )}
                    </FeedbackWorkspace>
                    <CollaborationIssues
                      project={problem.project}
                      selfId={context.session.researcherId ?? ''}
                      request={issue}
                      refresh={resource.refresh}
                      onRevealFeedback={revealFeedback}
                    />
                  </Panel>
                ) : (
                  <Panel title={tx('协作研究', 'Collaborative research')}>
                    <p>
                      {tx(
                        '将这份运行关联到定理项目后，可在这里共同讨论、评审和记录决议。',
                        'Attach this run to a theorem project to discuss, review and record decisions here.',
                      )}
                    </p>
                    <ProjectFromProblem problem={problem} onCreated={projectCreated} />
                    <a class="button" href="theorems.html">
                      {tx('选择或创建定理项目', 'Choose or create a theorem project')}
                    </a>
                  </Panel>
                )}
              </>
            )}
            {selection.tab === 'outcomes' && (
              <>
                <ResearchOutcomeDelivery
                  problem={problem}
                  context={context}
                  onBrief={() => navigate({ tab: 'brief' })}
                />
                <LibraryTrialHistory context={context} runId={selection.run} />
                <ResearchProblemBudget key={`${problem.key}:${selection.run}`} problem={problem} />
                <Panel title={tx('用量与研究成果', 'Usage and research outcomes')}>
                  <p>
                    {formatTokens(problem.brief.usage.knownTokens)} {tx('已记录 Token', 'recorded tokens')} ·{' '}
                    {problem.brief.usage.missingEntries} {tx('条记录缺少用量', 'records without usage')}
                  </p>
                  <div class="problem-table-scroll">
                    <table class="problem-table">
                      <thead>
                        <tr>
                          {[tx('阶段', 'Stage'), tx('模型', 'Model'), 'Token', tx('金额估算', 'Estimated cost')].map(
                            label => (
                              <th key={label}>{label}</th>
                            ),
                          )}
                        </tr>
                      </thead>
                      <tbody>
                        {problem.brief.usage.entries.map(entry => (
                          <tr key={entry.id}>
                            <td>
                              <a href={entry.href}>
                                {
                                  {
                                    proof: tx('证明研究', 'Proof'),
                                    formalization: tx('形式化', 'Formalization'),
                                    explanation: tx('讲解', 'Explanation'),
                                  }[entry.stage]
                                }
                              </a>
                            </td>
                            <td>{entry.model}</td>
                            <td>{entry.tokens === null ? tx('未记录', 'Not recorded') : formatTokens(entry.tokens)}</td>
                            <td>
                              {entry.estimate ? `${entry.estimate.currency} ${entry.estimate.amount.toFixed(4)}` : '—'}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                  <p>
                    <a href={`workspace.html?tab=usage&run=${enc(selection.run)}`}>
                      {tx('管理单价与完整账本', 'Manage rates and the complete ledger')}
                    </a>
                  </p>
                  <h3>{tx('已关联成果', 'Linked outcomes')}</h3>
                  {problem.brief.outcomes.map(outcome => (
                    <p key={outcome.href}>
                      <a href={outcome.href}>
                        <Rich text={outcome.title} />
                      </a>
                      <br />
                      <code>{outcome.detail}</code>
                    </p>
                  ))}
                  {!problem.brief.outcomes.length && (
                    <Empty>{tx('这次研究还没有关联成果。', 'This run has no linked outcome yet.')}</Empty>
                  )}
                </Panel>
              </>
            )}
            {selection.tab === 'stages' && (
              <ProblemStages
                key={`${owner}:${problem.key}:${problem.brief.selectedRunId}`}
                problem={problem}
                context={context}
                refresh={resource.refresh}
              />
            )}
            {selection.tab === 'brief' && <BriefPreview brief={problem.brief} context={context} />}
          </div>
        </>
      )}
    </div>
  );
}
