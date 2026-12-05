import { describe, expect, it } from 'vitest';
import type { SolverRunState } from '../src/solver/archive';
import { agentTeamStateSchema, type AgentTeamState } from '../src/solver/agentTeamState';
import { agentTeamOverview } from '../src/solver/agentTeamViews';
import { buildTokenBudget } from '../src/solver/usageBudget';

const commit = 'a'.repeat(40),
  artifactId = 'b'.repeat(64);
function fixture(): SolverRunState {
  return {
    turns: 5,
    agentTeam: agentTeamStateSchema.parse({
      schema: 'theorem-os.agent-team.v1',
      workers: [
        {
          id: 'child',
          role: 'researcher',
          worktree: '/isolated/child',
          seedCommit: commit,
          phase: 'running',
          status: 'running',
          cursor: 0,
          turns: 3,
          tasks: [{ id: 'current', sequence: 1, message: 'Prove the requested helper.', status: 'running' }],
        },
      ],
      events: [],
      deliveries: [],
      adoptions: [],
      operations: [],
    }),
  } as SolverRunState;
}

const viewTeam = (state: SolverRunState) => agentTeamOverview(state, state.tokenBudget ?? buildTokenBudget(0, []));

describe('bounded historical team observations', () => {
  it('retains the current task, the next queued task and recent results instead of all queued objectives', () => {
    const state = fixture(),
      worker = state.agentTeam!.workers[0]!;
    worker.tasks.unshift({
      id: 'finished',
      message: 'Investigate.',
      status: 'completed',
      summary: 'Useful negative evidence.',
    });
    worker.tasks.push(
      ...Array.from({ length: 20 }, (_, index) => ({
        id: `queued-${index}`,
        message: 'Follow-up.',
        status: 'queued' as const,
      })),
    );
    const overview = viewTeam(state);
    expect(overview.workers[0].tasks.map(task => task.id)).toEqual(['finished', 'current', 'queued-0', 'queued-19']);
    expect(overview.workers[0].queuedTaskCount).toBe(20);
  });

  it('prioritizes active members and keeps the most recent retired members within the display limit', () => {
    const state = fixture(),
      team = state.agentTeam!,
      worker = team.workers[0]!;
    team.workers.push(
      ...Array.from({ length: 20 }, (_, index) => ({
        ...worker,
        id: `retired-${index}`,
        status: 'stopped' as const,
        tasks: [],
      })),
    );
    team.workers.push({ ...worker, id: 'active-peer', tasks: [] });
    const overview = viewTeam(state);
    expect(overview.workers.map(item => item.id)).toEqual(['child', 'retired-18', 'retired-19', 'active-peer']);
    expect(overview.omissions.workers).toBe(18);
  });

  it('retains an in-progress integration among many old results and exposes writer shutdown separately', () => {
    const state = fixture(),
      team = state.agentTeam!,
      worker = team.workers[0]!;
    worker.status = 'idle';
    worker.phase = 'prepared';
    worker.tasks[0].status = 'completed';
    team.adoptions = Array.from({ length: 20 }, (_, index) => ({
      id: `adoption-${index}`,
      deliveryId: artifactId,
      targetId: 'child',
      status: index ? 'completed' : 'integrating',
    }));
    expect(viewTeam(state).adoptions.some(item => item.id === 'adoption-0')).toBe(true);
    expect(viewTeam(state).workers[0].activity).toBe('integrating');
    worker.writerStopUnconfirmed = { at: 123, reason: 'The writer has not stopped.' };
    expect(viewTeam(state).workers[0].activity).toBe('stopping');
    expect(viewTeam(state).workers[0].status).toBe('idle');
  });

  it('projects shared and recorded task budgets with explicit unknown historical turn limits', () => {
    const state = fixture(),
      team = state.agentTeam!;
    state.tokenBudget = {
      maxTotalTokens: 10000,
      enforcement: 'provider-observed-upstream-request-limit',
      status: 'available',
      reportedTotalTokens: 2000,
      usageComplete: true,
      overrunTokens: 0,
    };
    Object.assign(team, {
      hostLimits: { maxTurns: 20, maxTotalTokens: 10000 },
      leadReserve: { tokens: 1000, turns: 2 },
    });
    Object.assign(team.workers[0].tasks[0], { budget: { tokens: 3000, turns: 4 }, turns: 2 });
    state.taskUsage = { current: { totalTokens: 500 } };
    const overview = viewTeam(state);
    expect(overview.budget).toMatchObject({
      maxTurns: 20,
      turnLimitKnown: true,
      remaining: { tokens: 8000, turns: 15 },
      childRemaining: { tokens: 7000, turns: 13 },
    });
    expect(overview.workers[0].tasks[0].budget.remaining).toEqual({ tokens: 2500, turns: 2 });
    delete (team as AgentTeamState & { hostLimits?: unknown }).hostLimits;
    expect(viewTeam(state).budget).toMatchObject({ turnLimitKnown: false, remaining: { turns: null } });
  });

  it('projects activity, cumulative task use and pending proof work from the saved records without copying receipts', () => {
    const state = fixture(),
      worker = state.agentTeam!.workers[0]!,
      task = worker.tasks[0];
    state.agentTeam!.hostLimits = { maxTurns: 10, maxTotalTokens: 0 };
    worker.lastActivity = { at: 1234, event: 'item/started', itemType: 'commandExecution' };
    worker.usage = { totalTokens: 1200 };
    worker.requestUsageAccounting = {
      startedRequests: 3,
      reportedRequests: 2,
      pendingRequests: 1,
      incomplete: false,
      receipts: [{ requestId: 'private-receipt', startedAt: 1, status: 'pending', taskId: task.id }],
    };
    worker.pendingDelivery = {
      taskId: task.id,
      seedCommit: commit,
      commit,
      sourceDigest: artifactId,
      declarations: [{ file: 'Main.lean', name: 'helper', type: 'True' }],
    };
    worker.pendingPeerDeliveries = Array.from({ length: 20 }, (_, index) => String(index).padStart(64, '0'));
    task.turns = 2;
    task.budget = { tokens: 2000, turns: 4 };
    state.taskUsage = { [task.id]: { totalTokens: 500 } };
    const view = viewTeam(state).workers[0];
    expect(view.lastActivity).toEqual(worker.lastActivity);
    expect(view.activity).toBe('checking');
    expect(view.usage).toEqual({
      reportedTotalTokens: 1200,
      usageComplete: false,
      startedRequests: 3,
      reportedRequests: 2,
      pendingRequests: 1,
      pending: true,
    });
    expect(view.pendingDelivery).toEqual({ taskId: task.id, commit, sourceDigest: artifactId, declarationCount: 1 });
    expect(view.pendingPeerDeliveryCount).toBe(20);
    expect(view.pendingPeerDeliveries).toEqual(worker.pendingPeerDeliveries.slice(-8));
    expect(view.tasks[0].budget).toMatchObject({
      tokens: 2000,
      turns: 4,
      used: { tokens: 500, turns: 2 },
      remaining: { tokens: 1500, turns: 2 },
      usageUnavailable: false,
    });
    expect(JSON.stringify(view)).not.toContain('private-receipt');
    worker.requestUsageAccounting.pendingRequests = 0;
    worker.requestUsageAccounting.incomplete = true;
    expect(viewTeam(state).workers[0].usage).toMatchObject({
      usageComplete: false,
      pendingRequests: 0,
      pending: false,
    });
  });
});
