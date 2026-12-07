import fs from 'node:fs';
import path from 'node:path';
import { assertMathCanonicalPath } from '../math/paths';
import { mathDigest } from '../math/mathRuntimeIo';
import type { ProofCheck } from './modules/evidence';
import type { ProofReferences } from './proofReferences';
import type { DeliveryArtifactManifest } from './deliveryArtifacts';
import type { CooperativeTask } from './tasks';
import type { KnowledgeUse } from './knowledgeUsage';
import type { ResearchRecord } from './researchRecords';
import type { ProofSearchCheckpointReference } from './proofSearchRecords';
import type { MathematicalGap, MathematicalGapScope } from './mathematicalGaps';
import type { CheckOutcome, NextCheckScope } from './nextCheckContract';
import type { ResearchSourceUse } from './researchReferences';

// Long-lived task graphs can exceed a short prompt's display allowance. Keep the
// complete host response bounded by the committed-source reader's byte allowance.
export const MAX_RESEARCH_NOTES_BYTES = 1_000_000;
// Explicit research snapshots carry up to 1 MB of Lean sources alongside the
// complete finding. Allow bounded JSON escaping without rejecting existing files.
export const MAX_DELIVERY_LINE_BYTES = 16_000_000;

export function appendDeliveryEvent(worktree: string, file: string, event: unknown): void {
  if (!/^DELIVERIES-[a-f0-9]{64}\.jsonl$/u.test(file)) throw new Error('math_delivery_log_invalid');
  const output = path.join(worktree, file);
  assertMathCanonicalPath(output);
  const line = JSON.stringify(event) + '\n';
  if (Buffer.byteLength(line) > MAX_DELIVERY_LINE_BYTES) throw new Error('math_delivery_line_too_large');
  const fd = fs.openSync(
    output,
    fs.constants.O_WRONLY |
      fs.constants.O_APPEND |
      fs.constants.O_CREAT |
      fs.constants.O_NOFOLLOW |
      fs.constants.O_NONBLOCK,
    0o600,
  );
  try {
    const stat = fs.fstatSync(fd);
    if (!stat.isFile() || stat.nlink !== 1) throw new Error('math_delivery_log_invalid');
    fs.writeFileSync(fd, line);
    fs.fsyncSync(fd);
  } finally {
    fs.closeSync(fd);
  }
}

/** A research control response is explicit; JSON used to explain mathematics stays prose. */
function researchResponse(text: string, textField?: string): unknown {
  const blocks = [...text.matchAll(/```([a-z-]+)\s*\n([\s\S]*?)\n```/gu)];
  const explicit = blocks.filter(block => block[1] === 'math-result');
  if (explicit.length > 1) throw new Error('math_math-result_requires_one_block');
  if (explicit.length) return JSON.parse(explicit[0][2]);
  // A different control response must never become an ordinary research finding.
  if (/```math-[a-z-]+\s*\n/u.test(text)) throw new Error('math_math-result_requires_one_block');
  if (text.startsWith('{')) return JSON.parse(text);
  const researchKeys =
    /"(?:summary|conclusion|taskId|taskDigest|mathematicalGap|lemmaRequests|remainingObligations|evidenceRefs|blockers|knowledgeUses|leanChecks)"\s*:/u;
  const legacy = blocks.filter(block => {
    if (!['math', 'json'].includes(block[1]) || !block[2].trimStart().startsWith('{')) return false;
    try {
      const value = JSON.parse(block[2]);
      return (
        value &&
        typeof value === 'object' &&
        !Array.isArray(value) &&
        Object.keys(value).some(key => researchKeys.test(JSON.stringify(key) + ':'))
      );
    } catch {
      return researchKeys.test(block[2]);
    }
  });
  if (legacy.length > 1) throw new Error('math_math-result_requires_one_block');
  if (legacy.length) return JSON.parse(legacy[0][2]);
  return textField && text ? { [textField]: text } : undefined;
}

/** The same parser also reads immutable checkpoint text without consulting a live workspace. */
export function parseMathResponse(
  text: string,
  legacyFence: 'math-result',
  bindings: Record<string, unknown> = {},
  textField?: string,
): any {
  const errorPrefix = `math_${legacyFence}`;
  const value = researchResponse(text.trim(), textField);
  if (value === undefined) throw new Error(`${errorPrefix}_requires_one_block`);
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('math_response_invalid');
  return { ...bindings, ...value };
}

/** One versioned record for hints, conditional sketches, proofs, reviews and failures. */
export type DeliveryRecord = {
  id: string;
  submissionId?: string;
  assignmentKey?: string;
  statementReviewId?: string;
  producer: string;
  taskId?: string;
  taskDigest?: string;
  groupId?: string;
  /** Additional submission IDs coalesced into this record within the same assignment. */
  submissionAliases?: readonly string[];
  kind: 'progress' | 'research' | 'proof' | 'review' | 'backtranslation' | 'statement-review' | 'failure';
  status: 'advisory' | 'conditional' | 'verified' | 'failed' | 'superseded' | 'accepted' | 'changes_requested';
  statement: string;
  premises: readonly string[];
  dependencies: { taskId: string; taskDigest: string }[];
  remainingObligations: readonly string[];
  summary: string;
  evidenceRefs: readonly string[];
  createdAt: number;
  commit?: string;
  sourceDigest?: string;
  /** Host probe finding retained across publication and archive recovery. */
  hostAdvisorySummary?: string;
  /** Host identity for the complete advisory finding, separate from the short delivery summary. */
  findingDigest?: string;
  /** Each publication retains its own complete finding, including during an active proof. */
  finding?: string;
  /** A later handoff requested a Lead decision on this same immutable finding. */
  leadDecisionRequested?: true;
  researchRecord?: ResearchRecord;
  knowledgeUses?: readonly KnowledgeUse[];
  mathematicalGap?: MathematicalGap;
  mathematicalGapScope?: MathematicalGapScope;
  checkOutcome?: CheckOutcome;
  checkOutcomeScope?: NextCheckScope;
  evidence?: {
    passed: boolean;
    verification: Pick<ProofCheck['verification'], 'status' | 'targetCommit'> & { results: { receiptId: string }[] };
  };
  actualReferences?: ProofReferences;
  artifacts?: DeliveryArtifactManifest;
  artifactWarning?: string;
  /** Host-retained advisory search history; COOPERATION exposes a task-scoped worker copy for recovery. */
  searchCheckpoint?: ProofSearchCheckpointReference;
  lemmaRequests?: readonly CooperativeTask[];
  sourceUses?: readonly ResearchSourceUse[];
};

export function deliveryFinding(record: DeliveryRecord, nodeFinding?: string): string | undefined {
  const finding = record.finding ?? nodeFinding;
  return record.kind === 'research' && typeof finding === 'string' && record.findingDigest === mathDigest(finding)
    ? finding
    : undefined;
}

type DeliveryLogEntry = {
  line?: string;
  error?: 'math_delivery_line_too_large' | 'math_delivery_log_rewritten';
  offset: number;
  discardingOversized: boolean;
};
type DeliveryLogBatch = { entries: DeliveryLogEntry[]; offset: number; discardingOversized: boolean; hasMore: boolean };

/** Read one bounded batch of complete appended lines, starting at the durable cursor. */
export function readDeliveryLines(file: string, offset: number, discardingOversized = false): DeliveryLogBatch {
  if (!Number.isSafeInteger(offset) || offset < 0) throw new Error('math_delivery_log_invalid');
  if (!fs.existsSync(file)) return { entries: [], offset, discardingOversized, hasMore: false };
  assertMathCanonicalPath(file);
  const fd = fs.openSync(file, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW | fs.constants.O_NONBLOCK);
  try {
    const stat = fs.fstatSync(fd);
    if (!stat.isFile() || stat.nlink !== 1) throw new Error('math_delivery_log_invalid');
    if (stat.size < offset) {
      // The rewritten bytes may repeat old events. Skip the snapshot and discard any unfinished line.
      const last = Buffer.alloc(1);
      const partial = stat.size > 0 && fs.readSync(fd, last, 0, 1, stat.size - 1) === 1 && last[0] !== 10;
      const entry: DeliveryLogEntry = {
        error: 'math_delivery_log_rewritten',
        offset: stat.size,
        discardingOversized: partial,
      };
      return { entries: [entry], offset: entry.offset, discardingOversized: partial, hasMore: false };
    }
    const buffer = Buffer.alloc(Math.min(stat.size - offset, MAX_DELIVERY_LINE_BYTES + 1));
    const size = fs.readSync(fd, buffer, 0, buffer.length, offset);
    const hasMore = offset + size < stat.size;
    let start = 0;
    // A rejected long line may span several polls; never parse its trailing fragment.
    if (discardingOversized) {
      const newline = buffer.subarray(0, size).indexOf(10);
      if (newline < 0) return { entries: [], offset: offset + size, discardingOversized: true, hasMore };
      start = newline + 1;
      discardingOversized = false;
    }
    const entries: DeliveryLogEntry[] = [];
    while (start < size) {
      const newline = buffer.subarray(0, size).indexOf(10, start);
      if (newline < 0) {
        if (start === 0 && size > MAX_DELIVERY_LINE_BYTES) {
          start = size;
          discardingOversized = true;
          entries.push({ error: 'math_delivery_line_too_large', offset: offset + start, discardingOversized: true });
        }
        break;
      }
      const line = buffer.subarray(start, newline).toString('utf8');
      start = newline + 1;
      entries.push({ line, offset: offset + start, discardingOversized: false });
    }
    return { entries, offset: offset + start, discardingOversized, hasMore };
  } finally {
    fs.closeSync(fd);
  }
}

/** Advance only after the caller handles an entry. Failed intake leaves it available for retry. */
export function* pendingDeliveryLines(
  file: string,
  cursors: Record<string, number>,
  key: string,
  onAdvance: () => void,
  mode: 'batch' | 'drain' = 'batch',
) {
  const discardKey = key + '/discardingOversized';
  const advance = ({ offset, discardingOversized }: Pick<DeliveryLogBatch, 'offset' | 'discardingOversized'>) => {
    const discarding = Number(discardingOversized);
    if ((cursors[key] ?? 0) === offset && (cursors[discardKey] ?? 0) === discarding) return;
    cursors[key] = offset;
    cursors[discardKey] = discarding;
    onAdvance();
  };
  for (;;) {
    const offset = cursors[key] ?? 0;
    const batch = readDeliveryLines(file, offset, cursors[discardKey] === 1);
    for (const entry of batch.entries) {
      yield entry;
      advance(entry);
    }
    advance(batch);
    if (mode === 'batch' || !batch.hasMore || batch.offset <= offset) return;
  }
}
