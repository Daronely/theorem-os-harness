import { canonicalMathJson, mathDigest } from '../math/mathRuntimeIo';
import {
  isAdvisoryTask,
  taskVersion,
  type CooperativeTask,
  type TaskAssignment,
  type TaskConnectionCheck,
} from './tasks';

const referencesDigest = (assignment: TaskAssignment) => mathDigest(canonicalMathJson(assignment.dependencies ?? []));
const basisDigest = ({ basisDigest: _basis, ...basis }: TaskConnectionCheck) => mathDigest(canonicalMathJson(basis));
/** M2 still checks every assumption's exact type and version and never accepts a conditional goal. */
export function hasTaskConnectionCheck(task: CooperativeTask, assignment: TaskAssignment): boolean {
  const check = assignment.connectionCheck;
  return Boolean(
    check &&
    !isAdvisoryTask(task) &&
    task.conditional !== false &&
    check.schema === 'theorem-os.consumer-connection.v1' &&
    check.consumer?.taskId === task.id &&
    check.consumer.taskDigest === taskVersion(task) &&
    assignment.taskId === task.id &&
    assignment.taskDigest === check.consumer.taskDigest &&
    check.seedCommit === assignment.seedCommit &&
    check.routeId === assignment.routeId &&
    check.dependenciesDigest === referencesDigest(assignment) &&
    (check.workerId === undefined || check.workerId === assignment.workerId) &&
    (check.assignmentId === undefined || check.assignmentId === assignment.assignmentId) &&
    check.environmentDigest &&
    check.problemReceiptDigest &&
    Array.isArray(check.inputs) &&
    check.inputs.length &&
    new Set(check.inputs.map(input => input.taskId)).size === check.inputs.length &&
    check.inputs.every(input =>
      assignment.dependencies?.some(
        reference => reference.taskId === input.taskId && reference.taskDigest === input.taskDigest,
      ),
    ) &&
    (check.assumedInputs === undefined ||
      (Array.isArray(check.assumedInputs) &&
        check.workerId === assignment.workerId &&
        check.assignmentId === assignment.assignmentId &&
        new Set(check.assumedInputs.map(input => input.taskId)).size === check.assumedInputs.length &&
        check.assumedInputs.every(input =>
          check.inputs.some(
            reference => reference.taskId === input.taskId && reference.taskDigest === input.taskDigest,
          ),
        ))) &&
    check.basisDigest === basisDigest(check),
  );
}
