import type { ResearchBriefTask } from '../researchWorkspaceTypes';
import type { ResearchProblem } from '../researchProblemTypes';

export type ProblemAttentionItem = {
  id: string;
  kind: 'approval' | 'dependency' | 'blocker' | 'feedback' | 'handoff' | 'issue' | 'claim';
  title: string;
  detail: string;
  owners: { id: string; name: string; kind: 'human' | 'agent' }[];
  taskRef?: { id: string; version: string; commit?: string };
  feedbackId?: string;
  href?: string;
  action: string;
};
export function problemTaskOwners(problem: ResearchProblem, task: ResearchBriefTask): ProblemAttentionItem['owners'] {
  const humans = (problem.project?.assignments ?? [])
    .filter(
      item =>
        item.status === 'claimed' &&
        item.continuation?.action !== 'end' &&
        item.target.runId === problem.brief.selectedRunId &&
        item.target.taskRef?.id === task.id &&
        item.target.taskRef.version === task.version,
    )
    .map(item => ({ id: item.author.id, name: item.author.displayName, kind: 'human' as const }));
  return [
    ...humans,
    ...(task.agents ?? []).map(agent => ({
      id: agent.id,
      name: [agent.role, agent.id].filter(Boolean).join(' · '),
      kind: 'agent' as const,
    })),
  ];
}
/** Summarize existing work; this view owns no additional todo state. */
export function problemAttention(
  problem: ResearchProblem,
  language: 'zh' | 'en',
  selfId?: string,
): ProblemAttentionItem[] {
  const tx = (zh: string, en: string) => (language === 'en' ? en : zh);
  const { brief, project } = problem,
    items: ProblemAttentionItem[] = [];
  const currentTask = (target: { runId: string; taskRef?: { id: string; version: string } }) =>
    target.runId === brief.selectedRunId
      ? brief.tasks.find(task => task.id === target.taskRef?.id && task.version === target.taskRef.version)
      : undefined;
  const taskRef = (task: ResearchBriefTask) => ({ id: task.id, version: task.version, commit: task.commit });
  const taskHref = (task: ResearchBriefTask) =>
    project
      ? `theorems.html?${new URLSearchParams({ id: project.id, run: brief.selectedRunId, task: task.id, taskVersion: task.version })}#collaboration-task-workspace`
      : task.href;
  if (!brief.accepted && brief.planApproval?.status === 'pending')
    items.push({
      id: 'plan-approval',
      kind: 'approval',
      title: tx('研究计划等待你审阅', 'Research plan awaits human review'),
      detail: brief.planApproval.planVersion ?? tx('当前计划', 'Current plan'),
      owners: [],
      href: brief.runHref,
      action: tx('审阅并决定是否执行', 'Review and decide whether to proceed'),
    });
  for (const task of brief.tasks) {
    const dependencies = task.dependsOn
      .map(id => brief.tasks.find(item => item.id === id))
      .filter((item): item is ResearchBriefTask => Boolean(item));
    const unresolved = dependencies.filter(
      item =>
        !item.checks.some(check => check.passed) &&
        !['proved', 'checked'].includes(item.proofStatus) &&
        !['completed', 'integrated', 'done'].includes(item.status),
    );
    const missing = task.dependsOn.filter(id => !brief.tasks.some(item => item.id === id));
    if (!brief.accepted && (unresolved.length || missing.length)) {
      const next = unresolved[0];
      items.push({
        id: `dependency:${task.id}`,
        kind: 'dependency',
        title: tx(`${task.title} 的前置步骤尚待完成`, `Prerequisites for ${task.title} remain open`),
        detail: [
          ...unresolved.map(item => item.title),
          ...missing.map(id => tx(`${id}（当前记录缺失）`, `${id} (absent from this record)`)),
        ].join(tx('；', '; ')),
        owners: problemTaskOwners(problem, next ?? task),
        taskRef: taskRef(next ?? task),
        action: next
          ? tx('查看这个前置步骤', 'Review this prerequisite')
          : tx('核对依赖记录', 'Review dependency records'),
      });
    }
    const blockers = (brief.blockers ?? []).filter(
      item =>
        item.taskId === task.id &&
        item.taskVersion === task.version &&
        !['closed', 'superseded', 'resolved'].includes(item.status),
    );
    if (
      !brief.accepted &&
      (task.feedback ||
        blockers.length ||
        (!task.checks.some(check => check.passed) &&
          (task.proofStatus === 'failed' || task.checks.some(check => !check.passed))))
    )
      items.push({
        id: `blocker:${task.id}`,
        kind: 'blocker',
        title: task.title,
        detail:
          task.feedback ||
          blockers.map(item => `${item.mechanism} · ${item.status}`).join('\n') ||
          tx('这一版本的证明或检查未通过。', 'The proof or check for this version failed.'),
        owners: problemTaskOwners(problem, task),
        taskRef: taskRef(task),
        action: tx('核对推导与检查', 'Review derivation and checks'),
      });
    const humans = problemTaskOwners(problem, task).filter(owner => owner.kind === 'human');
    if (humans.length && !task.checks.some(check => check.passed))
      items.push({
        id: `claim:${task.id}`,
        kind: 'claim',
        title: task.title,
        detail: tx('这一任务版本已有人认领。', 'This task version has been claimed.'),
        owners: humans,
        taskRef: taskRef(task),
        href: taskHref(task),
        action: tx('打开认领与提交工作区', 'Open claim and submission workspace'),
      });
  }
  for (const feedback of project?.feedback ?? []) {
    if (
      feedback.target?.runId !== brief.selectedRunId ||
      feedback.kind === 'discussion' ||
      feedback.continuation?.action === 'end' ||
      feedback.supersededBy ||
      feedback.execution.status === 'superseded' ||
      feedback.proofCheck?.status === 'superseded'
    )
      continue;
    const needsInfo = feedback.decision.status === 'needs-info';
    const candidate = feedback.kind === 'proof-submission';
    const needsReview =
      feedback.candidateDelivery?.status === 'awaiting-review' ||
      Boolean(candidate && feedback.review && feedback.decision.status === 'pending');
    const pending = !candidate && feedback.decision.status === 'pending';
    const newAttempt =
      feedback.candidateDelivery?.status === 'approved' &&
      feedback.payload &&
      'base' in feedback.payload &&
      feedback.payload.libraryTrial?.requiresNewAttempt;
    const failed = feedback.delivery.status === 'failed' || feedback.execution.status === 'failed';
    if (!needsInfo && !needsReview && !failed && !pending && !newAttempt) continue;
    const task = currentTask(feedback.target),
      previousReviewer = feedback.review?.reviewer?.id !== feedback.author.id ? feedback.review?.reviewer : undefined;
    const reviewer =
      previousReviewer &&
      (project!.owner.id === previousReviewer.id ||
        project!.members.some(member => member.researcherId === previousReviewer.id && member.role === 'collaborator'))
        ? previousReviewer
        : undefined;
    const needsReassignment = Boolean(needsReview && previousReviewer && !reviewer);
    items.push({
      id: `feedback:${feedback.id}`,
      kind: 'feedback',
      title: needsInfo
        ? tx('评审需要补充信息', 'Review needs more information')
        : needsReassignment
          ? tx('候选需要重新指定评审人', 'Candidate needs a new reviewer')
          : needsReview
            ? tx('候选结果等待评审', 'Candidate awaits review')
            : newAttempt
              ? tx('已批准的方案需要新尝试', 'Approved proposal requires a new attempt')
              : pending
                ? tx('反馈正在等待处理', 'Feedback awaits a response')
                : tx('反馈执行遇到问题', 'Feedback execution failed'),
      detail: feedback.decision.reason || feedback.delivery.reason || feedback.text,
      owners: needsInfo
        ? [{ id: feedback.author.id, name: feedback.author.displayName, kind: 'human' }]
        : reviewer
          ? [{ id: reviewer.id, name: reviewer.displayName, kind: 'human' }]
          : needsReassignment
            ? [{ id: project!.owner.id, name: project!.owner.displayName, kind: 'human' }]
            : pending && task
              ? problemTaskOwners(problem, task)
              : [],
      ...(task ? { taskRef: taskRef(task) } : {}),
      feedbackId: feedback.id,
      href: `problem.html?${new URLSearchParams({
        run: brief.selectedRunId,
        project: project!.id,
        tab: 'discussion',
        feedback: feedback.id,
        ...(task ? { task: task.id, taskVersion: task.version, ...(task.commit ? { commit: task.commit } : {}) } : {}),
      })}#feedback-${feedback.id}`,
      action: needsInfo
        ? tx('查看意见并补充', 'Read comments and respond')
        : needsReview
          ? tx('打开评审记录', 'Open review record')
          : newAttempt
            ? tx('查看方案并准备新尝试', 'Review proposal and prepare a new attempt')
            : pending
              ? tx('查看处理记录', 'Open response record')
              : tx('查看失败回执', 'Inspect failure record'),
    });
  }
  for (const handoff of problem.collaboration?.handoffs ?? []) {
    if (handoff.status !== 'pending' || handoff.continuation?.action === 'end') continue;
    const task = currentTask(handoff.target);
    if (!task) continue;
    items.push({
      id: `handoff:${handoff.id}`,
      kind: 'handoff',
      title: tx('任务交接等待确认', 'Task handoff awaits confirmation'),
      detail: handoff.note,
      owners: [{ id: handoff.recipient.id, name: handoff.recipient.displayName, kind: 'human' }],
      taskRef: taskRef(task),
      href: taskHref(task),
      action: tx('查看并回应交接', 'Review and respond to handoff'),
    });
  }
  const version = project?.runs.find(binding => binding.runId === brief.selectedRunId)?.statementVersionId;
  for (const issue of problem.collaboration?.issues ?? [])
    if (
      issue.status === 'open' &&
      (issue.target
        ? issue.target.runId === brief.selectedRunId
        : !issue.statementVersionId || issue.statementVersionId === version)
    ) {
      const task = issue.target ? currentTask(issue.target) : undefined;
      items.push({
        id: `issue:${issue.id}`,
        kind: 'issue',
        title: issue.title,
        detail: issue.text,
        owners: [],
        ...(task ? { taskRef: taskRef(task) } : {}),
        href: `problem.html?${new URLSearchParams({ run: brief.selectedRunId, project: project!.id, tab: 'discussion' })}#issue-${issue.id}`,
        action: tx('参与议题并提出方案', 'Join the issue and propose a solution'),
      });
    }
  const rank = (item: ProblemAttentionItem) => {
    if (item.kind === 'approval') return 0;
    const personal = Boolean(selfId && item.owners.some(owner => owner.kind === 'human' && owner.id === selfId));
    if (item.kind === 'feedback') {
      const record = project?.feedback.find(feedback => feedback.id === item.feedbackId);
      return record?.decision.status === 'needs-info' ||
        record?.candidateDelivery?.status === 'awaiting-review' ||
        Boolean(record?.review && record.decision.status === 'pending')
        ? personal
          ? 1
          : 2
        : 4;
    }
    return { handoff: personal ? 1 : 3, blocker: 4, dependency: 5, issue: 6, claim: 7 }[item.kind];
  };
  const personal = (item: ProblemAttentionItem) =>
    Number(Boolean(selfId && item.owners.some(owner => owner.kind === 'human' && owner.id === selfId)));
  return items.sort((a, b) => rank(a) - rank(b) || personal(b) - personal(a));
}
