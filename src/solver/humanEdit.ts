import fs from 'node:fs';
import path from 'node:path';
import { parseMathJson, readMathFile, withMathRuntimeLease } from '../math/mathRuntimeIo';
import { readRunInspection } from './inspection';
import { planApprovalInputSchema, planApprovalLog, planApprovalStatus } from './planApproval';

/** A damaged complete record must not block later requests or hide a queued ID. */
function* readQueuedObjects(log: string, maxBytes: number, incomplete: string): Generator<Record<string, unknown>> {
  if (!fs.existsSync(log)) return;
  const { bytes } = readMathFile(log, maxBytes);
  if (bytes.length && bytes[bytes.length - 1] !== 0x0a) throw new Error(incomplete);
  for (let start = 0; start < bytes.length;) {
    const end = bytes.indexOf(0x0a, start);
    const line = bytes.subarray(start, end);
    start = end + 1;
    if (!line.length) continue;
    let value: unknown;
    try {
      value = parseMathJson(line, 'math_human_log_invalid_json');
    } catch {
      continue;
    }
    if (value && typeof value === 'object' && !Array.isArray(value)) yield value as Record<string, unknown>;
  }
}

/** Append one complete line to a host-owned JSONL log; the solver reads it with its own cursor. */
function appendDurableLine(log: string, bytes: Buffer, invalid: string) {
  const fd = fs.openSync(
    log,
    fs.constants.O_CREAT |
      fs.constants.O_WRONLY |
      fs.constants.O_APPEND |
      fs.constants.O_NOFOLLOW |
      fs.constants.O_NONBLOCK,
    0o600,
  );
  try {
    const stat = fs.fstatSync(fd);
    if (!stat.isFile() || stat.nlink !== 1) throw new Error(invalid);
    let offset = 0;
    while (offset < bytes.length) offset += fs.writeSync(fd, bytes, offset, bytes.length - offset);
    fs.fsyncSync(fd);
  } finally {
    fs.closeSync(fd);
  }
}

/**
 * Queue a human approval of one exact plan version. The running solver records it, or rejects it when the
 * plan changed first; this only checks what the saved checkpoint already shows.
 */
export async function queuePlanApproval(run: string, value: unknown) {
  const parsed = planApprovalInputSchema.safeParse(value);
  if (!parsed.success) throw new Error('math_plan_approval_invalid');
  const { id, planVersion } = parsed.data,
    initial = readRunInspection(run);
  const directory = path.dirname(initial.stateFile);
  return withMathRuntimeLease(
    { lockPath: path.join(directory, 'plan-approvals.lock'), flockExecutable: '/usr/bin/flock' },
    async lease => {
      const { state, stateFile } = readRunInspection(run);
      const log = planApprovalLog(stateFile);
      let approvalCount = 0;
      for (const previous of readQueuedObjects(log, 1024 * 1024, 'math_plan_approval_incomplete_log')) {
        const approval = planApprovalInputSchema.safeParse(previous);
        if (!approval.success) continue;
        approvalCount++;
        if (approval.data.id !== id) continue;
        if (approval.data.planVersion !== planVersion) throw new Error('math_plan_approval_id_conflict');
        return { id, status: 'already_queued', planVersion };
      }
      const status = planApprovalStatus(state);
      if (status === 'not-required') throw new Error('math_plan_approval_not_required');
      if (state.phase === 'finished') throw new Error('math_plan_approval_run_inactive');
      if (status === 'approved') throw new Error('math_plan_approval_already_approved');
      if (status === 'awaiting-plan') throw new Error('math_plan_approval_plan_unavailable');
      if (planVersion !== state.cooperation?.planVersion) throw new Error('math_plan_approval_version_conflict');
      if (approvalCount >= 64) throw new Error('math_plan_approval_limit');
      lease.assertHeld();
      appendDurableLine(log, Buffer.from(JSON.stringify({ id, planVersion }) + '\n'), 'math_plan_approval_log_invalid');
      return { id, status: 'queued', planVersion };
    },
  );
}
