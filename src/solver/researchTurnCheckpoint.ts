import type { MathAgentActivity, MathAgentSession } from '../runtime/agentSession';
import { createSavedEditCheck } from './savedEditCheck';
import { createSoftSlice, type softSliceSettings } from './softSlice';

const nonToolItems = new Set(['reasoning', 'agentMessage', 'userMessage', 'contextCompaction']);
const interruptGraceMs = 10_000;

export type ResearchTurnCheckpointReason = 'math_saved_edit_checkpoint' | 'math_soft_slice_checkpoint';

const milestoneGuidance = {
  team: 'Ask teammates to save their files and report their results. ',
  skill:
    'Write .scratch/declaration-submission.json only if you have at least one locally compiled standalone helper to nominate. Never write an empty declarations array. ',
  legacy: 'Save standalone helpers in the owned Lean files for host checking. ',
};

/** Track a single model turn's opportunities to yield with its current work saved. */
export function createResearchTurnCheckpoint(input: {
  session: MathAgentSession;
  signal: AbortSignal;
  milestone?: { settings: ReturnType<typeof softSliceSettings>; mode: keyof typeof milestoneGuidance };
  savedEdit?: Omit<Parameters<typeof createSavedEditCheck>[0], 'signal'>;
  isCurrent(): boolean;
  close(): Promise<void>;
  onCompaction(): void;
  failureDetail(error: unknown): string | undefined;
  emit(event: string, details: Record<string, unknown>): void;
}) {
  const { session, signal, emit } = input;
  let reason: ResearchTurnCheckpointReason | undefined;
  let turnId: string | undefined;
  let finished = false;
  let runningTools = 0;
  let interruptTimer: ReturnType<typeof setTimeout> | undefined;
  let closing: Promise<void> | undefined;
  const live = () => !finished && !signal.aborted && input.isCurrent();
  const closeStalledTurn = () => {
    if (!live() || closing) return;
    closing = input.close();
    void closing.catch(() => {});
  };
  const interrupt = (event: string, details: Record<string, unknown>, checkpoint?: ResearchTurnCheckpointReason) => {
    if (!live() || interruptTimer) return;
    emit(event, details);
    reason = checkpoint ?? reason;
    interruptTimer = setTimeout(closeStalledTurn, interruptGraceMs);
    interruptTimer.unref();
    void session.interrupt().catch(closeStalledTurn);
  };
  const interruptAtMilestone = (boundary: 'tool' | 'wait-limit') =>
    interrupt('soft_slice_checkpoint_requested', { turnId, boundary }, 'math_soft_slice_checkpoint');

  const milestoneCurrent = () => live() && !interruptTimer && !reason;
  const milestone = input.milestone;
  const slice =
    milestone &&
    createSoftSlice(milestone.settings, {
      current: milestoneCurrent,
      notice: (trigger, completedCompactions) => {
        emit(trigger === 'time' ? 'soft_slice_milestone_requested' : 'compaction_circuit_breaker_triggered', {
          turnId,
          completedCompactions,
          graceMs: milestone.settings.graceMs,
        });
        void session
          .notify?.(
            milestoneGuidance[milestone.mode] +
              'Write fewer than 20 lines in worktree-root RESEARCH.md covering what is established, the exact obstruction, ' +
              'and the next route or smaller obligation. Save your files and return after the current request and tools settle.',
            session.advisoryNotifications === 'native-history' ? { mode: 'advisory' } : { waitForRequest: true },
          )
          .catch(error => {
            if (milestoneCurrent()) emit('soft_slice_notice_failed', { reason: input.failureDetail(error) });
          });
      },
      interrupt: () => interruptAtMilestone('wait-limit'),
    });

  const editController = input.savedEdit && new AbortController();
  const checkEdit =
    input.savedEdit && editController
      ? createSavedEditCheck({ ...input.savedEdit, signal: AbortSignal.any([signal, editController.signal]) })
      : undefined;
  let editProbe: Promise<void> | undefined;
  let editFailure: Error | undefined;

  return {
    get reason() {
      return reason;
    },
    start(id: string) {
      turnId = id;
      slice?.start();
    },
    onActivity({ event, itemType }: MathAgentActivity) {
      if (checkEdit && event === 'item_completed' && itemType === 'fileChange' && live()) {
        editProbe = checkEdit()
          .then(sourceDigest => {
            if (sourceDigest)
              interrupt('saved_edit_checkpoint_requested', { sourceDigest }, 'math_saved_edit_checkpoint');
          })
          .catch(error => {
            editFailure = error instanceof Error ? error : new Error('math_saved_edit_check_failed');
            interrupt('saved_edit_check_failed', { reason: editFailure.message });
          });
      }
      if (itemType === 'contextCompaction' && live()) {
        if (event === 'item_started' || event === 'item_completed') input.onCompaction();
        if (event === 'item_completed') slice?.compacted();
      } else if (itemType && !nonToolItems.has(itemType)) {
        if (event === 'item_started') runningTools++;
        if (event === 'item_completed') {
          runningTools = Math.max(0, runningTools - 1);
          if (!runningTools && session.usageSource !== 'upstream-requests' && slice?.useBoundary())
            interruptAtMilestone('tool');
        }
      }
    },
    atRequestBoundary() {
      if (runningTools || !slice?.useBoundary()) return false;
      reason = 'math_soft_slice_checkpoint';
      emit('soft_slice_checkpoint_requested', { turnId, boundary: 'request' });
      return true;
    },
    async finish(completed: boolean) {
      if (slice?.requested && completed) reason ??= 'math_soft_slice_checkpoint';
      finished = true;
      editController?.abort();
      slice?.stop();
      clearTimeout(interruptTimer);
      await editProbe;
      await closing;
      if (editFailure) throw editFailure;
    },
  };
}
