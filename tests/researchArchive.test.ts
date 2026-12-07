import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { canonicalMathJson, createMathJsonCheckpointWriter, mathDigest } from '../src/math/mathRuntimeIo';
import { readSolverRunState, writeSolverRunState, type SolverRunState } from '../src/solver/archive';
import type { ResearchBasis, ResearchRecord } from '../src/solver/researchRecords';
import { taskVersion, type CooperativeTask } from '../src/solver/tasks';

const task: CooperativeTask = {
  id: 'route',
  kind: 'research',
  objective: 'Investigate an exact estimate',
  dependsOn: [],
  revision: 0,
};
const finding = 'A diagonal family refutes the scoped estimate.';

describe('research completion archive schema', () => {
  let root: string, state: SolverRunState;
  beforeEach(() => {
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'research-archive-'));
    const basis: ResearchBasis = {
      schema: 'theorem-os.research-basis.v1',
      problemReceiptDigest: 'fixture-receipt',
      environmentDigest: 'fixture-environment',
      sourceDigest: 'fixture-source',
      taskId: task.id,
      taskDigest: taskVersion(task),
      dependencies: [],
    };
    const assignment = {
      taskId: task.id,
      taskDigest: basis.taskDigest,
      seedCommit: 'fixture-seed',
      workerId: 'researcher',
      assignmentId: 'fixture-assignment',
      researchBasis: structuredClone(basis),
    };
    const completion: ResearchRecord = {
      schema: 'theorem-os.research-record.v1',
      id: 'publication',
      taskId: assignment.taskId,
      taskDigest: assignment.taskDigest,
      assignmentKey: 'fixture-assignment-key',
      seedCommit: assignment.seedCommit,
      commit: 'fixture-delivery',
      basis,
      findingDigest: mathDigest(finding),
      complete: true,
    };
    state = {
      schema: 'deepscientist.math.solver.v1',
      runId: 'fixture',
      worktree: root,
      phase: 'running',
      turns: 0,
      model: 'fixture',
      effort: 'fixture',
      taskDigest: 'task',
      buildDigest: 'build',
      environmentDigest: 'fixture-environment',
      evaluatorDigest: 'fixture-evaluator',
      problem: { workspace: root, receiptDigest: 'fixture-receipt' },
      cooperation: {
        tasks: [{ task, status: 'completed', attempts: 1, assignment, finding, researchCompletion: completion }],
        deliveries: [
          {
            id: completion.id,
            producer: 'researcher',
            taskId: task.id,
            taskDigest: taskVersion(task),
            kind: 'research',
            status: 'advisory',
            statement: task.objective,
            premises: [],
            dependencies: [],
            remainingObligations: [],
            summary: finding,
            evidenceRefs: [],
            createdAt: 1,
            finding,
            findingDigest: completion.findingDigest,
            researchRecord: structuredClone(completion),
          },
        ],
        history: [{ task, status: 'completed', finding, researchCompletion: structuredClone(completion) }],
      },
    } as unknown as SolverRunState;
  });
  afterEach(() => fs.rmSync(root, { recursive: true, force: true }));
  const read = () => {
    const file = path.join(root, 'state.json');
    writeSolverRunState(file, state);
    return readSolverRunState(file);
  };

  it('retains archived goal progress and its proposed next checks', () => {
    const goalProgress = {
      schema: 'theoremos.goal-progress.v1',
      problemReceiptDigest: state.problem.receiptDigest,
      sequence: 2,
      goals: [
        {
          key: 'original',
          proofPath: 'Main.lean',
          theoremName: 'original',
          activeMs: 100,
          observedAt: 200,
          active: false,
          seenEvidence: [],
          closed: false,
          coreActiveMs: 80,
          coreFrontier: [{ taskId: 'helper', taskDigest: 'saved-task', contractDigest: 'saved-contract' }],
        },
      ],
      pending: { id: 'review-2', at: 200, goalKeys: ['original'], goalIds: ['original'] },
      decisions: [
        {
          id: 'review-1',
          at: 100,
          reason: 'Check the induction step.',
          goalKeys: ['original'],
          nextChecks: [
            {
              action: 'construction-check',
              targetTaskId: 'helper',
              objective: 'Check the base case.',
              expectedEvidence: 'A Lean diagnostic.',
            },
          ],
        },
      ],
    } as const;
    const file = path.join(root, 'state.json');
    fs.writeFileSync(
      file,
      JSON.stringify({
        ...state,
        cooperation: { ...state.cooperation, goalProgress },
      }),
    );
    expect(readSolverRunState(file).cooperation!.goalProgress).toEqual(goalProgress);
  });

  it('keeps canonical checkpoint bytes across no-op saves, in-place edits and file replacement', () => {
    const file = path.join(root, 'state.json');
    writeSolverRunState(file, state);
    const first = fs.statSync(file, { bigint: true });
    expect(fs.readFileSync(file, 'utf8')).toBe(canonicalMathJson(state));
    writeSolverRunState(file, state);
    expect(fs.statSync(file, { bigint: true }).ino).toBe(first.ino);

    const delivery = state.cooperation!.deliveries![0]!;
    delivery.evidenceRefs.push('new evidence');
    delete delivery.finding;
    writeSolverRunState(file, state);
    expect(fs.readFileSync(file, 'utf8')).toBe(canonicalMathJson(state));
    expect(readSolverRunState(file).cooperation!.deliveries![0]).toMatchObject({ evidenceRefs: ['new evidence'] });

    const replacement = path.join(root, 'replacement.json');
    fs.writeFileSync(replacement, '{}');
    fs.renameSync(replacement, file);
    writeSolverRunState(file, state);
    expect(fs.readFileSync(file, 'utf8')).toBe(canonicalMathJson(state));
    expect(fs.statSync(file).mode & 0o777).toBe(0o600);
  });

  it('persists deleted and truncated array slots without losing later entries or accepting undefined', () => {
    const file = path.join(root, 'checkpoint.json'),
      write = createMathJsonCheckpointWriter();
    const entries: (string | undefined)[] = ['first', 'removed', 'last'];
    write(file, entries);
    delete entries[1];
    write(file, entries);
    expect(fs.readFileSync(file, 'utf8')).toBe('["first",null,"last"]');
    entries.length = 2;
    write(file, entries);
    expect(fs.readFileSync(file, 'utf8')).toBe('["first",null]');
    entries[1] = undefined;
    expect(() => write(file, entries)).toThrow('math_runtime_invalid_json');
    expect(fs.readFileSync(file, 'utf8')).toBe('["first",null]');
  });

  it.each([undefined, [], ['relevant-candidate']])(
    'preserves the automatic candidate filter independently of the raw pool: %j',
    relevant => {
      state.knowledgeRetrievals = {
        dropped: 0,
        observations: [
          {
            sectionId: 'knowledge:route',
            catalogDigest: 'fixture-catalog',
            searchInputDigest: 'fixture-search',
            consumer: { taskId: task.id, taskDigest: taskVersion(task) },
            candidateIds: [],
            routeFindingIds: [],
            searchCandidateIds: ['weak-candidate', 'relevant-candidate'],
            ...(relevant === undefined ? {} : { relevantCandidateIds: relevant }),
            included: true,
            workerId: 'researcher',
            workerTurn: 1,
            runTurn: 1,
            contextDigest: 'fixture-context',
            at: 1,
          },
        ],
      };
      const restored = read();
      expect(restored.knowledgeRetrievals).toEqual(state.knowledgeRetrievals);
      expect(restored.knowledgeRetrievals!.observations[0]!.relevantCandidateIds).toEqual(relevant);
      expect(restored.cooperation!.tasks[0]!.proof).toBeUndefined();
    },
  );

  it('preserves the same immutable record in the node, delivery and history without creating proof evidence', () => {
    const restored = read(),
      node = restored.cooperation!.tasks[0]!;
    expect(node.assignment?.researchBasis).toEqual(state.cooperation!.tasks[0]!.assignment?.researchBasis);
    expect(node.researchCompletion).toEqual(state.cooperation!.tasks[0]!.researchCompletion);
    expect(restored.cooperation!.deliveries).toEqual(state.cooperation!.deliveries);
    expect(restored.cooperation!.history).toEqual(state.cooperation!.history);
    expect(node.status).toBe('completed');
    expect(node.finding).toBe(finding);
    expect(node.proof).toBeUndefined();
    expect(node.integratedCheck).toBeUndefined();
  });

  it('reads legacy checkpoints without inventing a completion record or a frozen assignment basis', () => {
    delete state.cooperation!.tasks[0]!.assignment!.researchBasis;
    delete state.cooperation!.tasks[0]!.researchCompletion;
    delete state.cooperation!.deliveries![0]!.researchRecord;
    delete state.cooperation!.history![0]!.researchCompletion;
    const restored = read();
    expect(restored.cooperation!.tasks[0]!.assignment?.researchBasis).toBeUndefined();
    expect(restored.cooperation!.tasks[0]!.researchCompletion).toBeUndefined();
    expect(restored.cooperation!.deliveries![0]!.researchRecord).toBeUndefined();
    expect(restored.cooperation!.history![0]!.researchCompletion).toBeUndefined();
    expect(restored.cooperation!.tasks[0]!.finding).toBe(finding);
    expect(restored.cooperation!.history![0]!.finding).toBe(finding);
  });

  it('reads an aggregate idle-peer wake without inventing per-peer history', () => {
    state.cooperation!.idlePeerWake = { at: 2000, workerIds: ['researcher'], count: 2 };
    const restored = read();

    expect(restored.cooperation!.idlePeerWake).toEqual(state.cooperation!.idlePeerWake);
    expect(restored.cooperation!.idlePeerWake!.episodes).toBeUndefined();
  });

  it('preserves saved per-peer idle episodes when reading a continuation source', () => {
    state.cooperation!.idlePeerWake = {
      at: 2000,
      workerIds: ['researcher'],
      count: 2,
      episodes: { researcher: { since: 1000, at: 2000, count: 2 }, engineer: { since: 500, at: 1500, count: 1 } },
    };

    const restored = read();

    expect(restored.cooperation!.idlePeerWake).toEqual(state.cooperation!.idlePeerWake);
    expect(restored.cooperation!.tasks).toEqual(state.cooperation!.tasks);
    expect(restored.cooperation!.deliveries).toEqual(state.cooperation!.deliveries);
  });

  it.each([{ since: -1 }, { at: 'not-a-timestamp' }, { count: 1.5 }, { unexpected: true }])(
    'rejects an invalid saved idle episode %j',
    invalid => {
      state.cooperation!.idlePeerWake = {
        at: 2000,
        workerIds: ['researcher'],
        count: 2,
        episodes: { researcher: { since: 1000, at: 2000, count: 2 } },
      };
      Object.assign(state.cooperation!.idlePeerWake.episodes!.researcher, invalid);

      expect(read).toThrow('math_resume_state_invalid:cooperation.idlePeerWake.episodes.researcher');
    },
  );

  it('rejects a malformed assignment basis instead of treating it as a legacy checkpoint', () => {
    state = structuredClone(state);
    Object.assign(state.cooperation!.tasks[0]!.assignment!.researchBasis!, { schema: 'unknown-research-basis' });
    expect(read).toThrow('math_resume_state_invalid:cooperation.tasks.0.assignment.researchBasis.schema');
  });

  it('rejects a malformed current completion content hash', () => {
    state = structuredClone(state);
    Object.assign(state.cooperation!.tasks[0]!.researchCompletion!, { findingDigest: 'not-a-content-digest' });
    expect(read).toThrow('math_resume_state_invalid:cooperation.tasks.0.researchCompletion.findingDigest');
  });

  it('validates research records embedded in deliveries', () => {
    state = structuredClone(state);
    Object.assign(state.cooperation!.deliveries![0]!.researchRecord!.basis, { environmentDigest: '' });
    expect(read).toThrow('math_resume_state_invalid:cooperation.deliveries.0.researchRecord.basis.environmentDigest');
  });

  it('validates research records retained in task history', () => {
    state = structuredClone(state);
    Object.assign(state.cooperation!.history![0]!.researchCompletion!, { taskId: 'another-task' });
    expect(read).toThrow('math_resume_state_invalid:cooperation.history.0.researchCompletion');
  });

  it('rejects duplicated full finding text in the research record schema', () => {
    state = structuredClone(state);
    Object.assign(state.cooperation!.tasks[0]!.researchCompletion!, { finding });
    expect(read).toThrow('math_resume_state_invalid:cooperation.tasks.0.researchCompletion');
  });
});
