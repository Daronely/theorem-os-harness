import { canonicalMathJson, mathDigest } from '../../src/math/mathRuntimeIo';
import type { TaskAssignment, TaskConnectionCheck } from '../../src/solver/tasks';

export function archivedConnectionCheck(
  assignment: TaskAssignment,
  identity: Pick<TaskConnectionCheck, 'environmentDigest' | 'problemReceiptDigest'>,
  assumedInputs = assignment.dependencies ?? [],
): TaskConnectionCheck {
  const inputs = assignment.dependencies ?? [];
  const receipt = {
    schema: 'theorem-os.consumer-connection.v1',
    consumer: { taskId: assignment.taskId, taskDigest: assignment.taskDigest },
    inputs,
    assumedInputs,
    seedCommit: assignment.seedCommit,
    workerId: assignment.workerId,
    assignmentId: assignment.assignmentId,
    dependenciesDigest: mathDigest(canonicalMathJson(inputs)),
    routeId: assignment.routeId,
    routesDigest: mathDigest('[]'),
    ...identity,
  } as const;
  return { ...receipt, basisDigest: mathDigest(canonicalMathJson(receipt)) };
}
