import crypto from 'node:crypto';
import { nativeProcess } from '../math/nativeProcess';
type Mailbox = InstanceType<NonNullable<typeof nativeProcess>['TeamMailbox']>;
import type {
  NativeAgentControlConnection,
  NativeAgentControlOptions,
  NativeAgentControlRequest,
} from '../runtime/nativeAgentControl';
import { canonicalMathJson, mathDigest } from '../math/mathRuntimeIo';
import type { AgentTeamState, AgentTeamWorker } from './agentTeamState';
import { AgentTeamOperations } from './agentTeamOperations';

type Json = Record<string, unknown>;
export type NativeTeamAcceptedChild = { agent: Json; configSnapshot: Json; submissionId: string };
export type NativeTeamSpawn = {
  sessionId: string;
  threadId: string;
  agentPath: string;
  parentThreadId: string;
  operationId: string;
  requestDigest: string;
  bootstrap: Json;
  initialInput: Json;
  message: string;
};

/** NativeChildBootstrap.initialHistory is the serde representation of Codex InitialHistory. */
export function nativeSpawnHistory(bootstrap: Json): 'fresh' | 'parent-history' | 'unknown' {
  const history = bootstrap.initialHistory;
  if (history === 'New') return 'fresh';
  if (
    history &&
    typeof history === 'object' &&
    Object.keys(history).length === 1 &&
    'Forked' in history &&
    Array.isArray(history.Forked)
  )
    return 'parent-history';
  return 'unknown';
}

export type AgentTeamNativeLifecycle = {
  spawn(input: NativeTeamSpawn, signal: AbortSignal): Promise<NativeTeamAcceptedChild>;
  followup(worker: AgentTeamWorker, input: Json, signal: AbortSignal): Promise<NativeTeamAcceptedChild>;
  interrupt(worker: AgentTeamWorker): Promise<void>;
  load(worker: AgentTeamWorker): Promise<void>;
  admit(worker: AgentTeamWorker, turnId: string): void;
};

const object = (value: unknown): Json => {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('math_team_native_object_required');
  return value as Json;
};
const text = (value: unknown): string => {
  if (typeof value !== 'string' || !value) throw new Error('math_team_native_identity_required');
  return value;
};

function nativeSource(source: unknown): Json {
  const value = object(source);
  return object(object(value.subagent).thread_spawn);
}

/** Copy the native task payload for the business ledger without decoding or changing its codec.
 * Upstream marks ordinary Direct tool messages Encrypted; only direct-plaintext/code-mode
 * messages use Plaintext. The attributed native input must still be forwarded unchanged. */
export function nativeTeamAssignmentMessage(input: Json): string {
  if (input.kind === 'message') {
    const message = object(input.message);
    if (message.kind !== 'plaintext' && message.kind !== 'encrypted')
      throw new Error('math_team_native_assignment_message_required');
    return text(message.text);
  }
  throw new Error('math_team_native_assignment_message_required');
}

/** One host-owned native tree; Rust retains the actual local mailbox/watch implementation. */
export class AgentTeamNativeControl {
  private readonly connections = new Map<string, { connection: NativeAgentControlConnection; bound: boolean }>();
  private readonly pending = new Map<string, { promise: Promise<Json>; digest: string }>();
  private readonly flushing = new Map<string, Promise<void>>();
  private readonly ordered = new Map<string, Promise<unknown>>();
  private readonly updates = new Map<string, Promise<unknown>>();

  private readonly mailbox?: Mailbox;

  constructor(
    private readonly archive: AgentTeamState,
    private readonly lifecycle: AgentTeamNativeLifecycle,
    private readonly save: () => void,
    private readonly operations = new AgentTeamOperations(archive.operations),
  ) {
    // Queue ownership transferred to a lost runtime is uncertain, never a read receipt.
    const state = archive.nativeControl;
    if (nativeProcess)
      this.mailbox = new nativeProcess.TeamMailbox(
        state?.sequence ?? 0,
        (state?.mailbox ?? []).map(({ threadId, status, sequence }) => ({ threadId, status, sequence })),
      );
    this.recoverMail();
  }

  options(actor: string): NativeAgentControlOptions {
    const worker = actor === 'lead' ? undefined : this.worker(actor);
    return {
      ...(worker?.native ? { bootstrap: worker.native.bootstrap, initialInput: worker.native.initialInput } : {}),
      request: (request, connection, context) => this.request(actor, request, connection, context.signal),
      disconnected: connection => {
        for (const [threadId, active] of this.connections)
          if (active.connection === connection) {
            this.detach(threadId);
            this.save();
          }
      },
      bound: async connection => {
        const threadId =
          actor === 'lead' ? this.archive.nativeControl?.rootThreadId : this.worker(actor).native!.threadId;
        const active = threadId && this.connections.get(threadId);
        if (!threadId || !active || active.connection !== connection)
          throw new Error('math_team_native_caller_changed');
        if (!connection.info) throw new Error('math_team_native_start_identity_changed');
        this.refresh(threadId, connection);
        active.bound = true;
        this.save();
        await this.flush(threadId);
        if (this.connection(threadId) !== connection) throw new Error('math_team_native_caller_changed');
      },
    };
  }

  private detach(threadId: string) {
    this.connections.delete(threadId);
    this.recoverMail(threadId);
  }

  private recoverMail(threadId?: string) {
    const entries = this.archive.nativeControl?.mailbox ?? [];
    if (this.mailbox) {
      for (const i of this.mailbox.recover(threadId)) entries[i]!.status = 'uncertain';
    } else
      for (const mail of entries)
        if ((threadId === undefined || mail.threadId === threadId) && mail.status === 'accepted')
          mail.status = 'uncertain';
  }

  private treeBinding() {
    const control = this.archive.nativeControl;
    return control && { sessionId: control.sessionId, rootThreadId: control.rootThreadId };
  }

  private worker(id: string) {
    const worker = this.archive.workers.find(item => item.id === id);
    if (!worker?.native) throw new Error('math_team_native_member_unknown');
    return worker;
  }

  private workerByThread(threadId: string) {
    const worker = this.archive.workers.find(item => item.native?.threadId === threadId);
    if (!worker?.native) throw new Error('math_team_native_member_unknown');
    return worker;
  }

  private identity(threadId: string) {
    const state = this.archive.nativeControl;
    if (!state) throw new Error('math_team_native_tree_unbound');
    if (threadId === state.rootThreadId) return { threadId, path: '/root' };
    const worker = this.workerByThread(threadId);
    return { threadId, path: worker.native!.agentPath };
  }

  private resolve(reference: string): string {
    const state = this.archive.nativeControl!;
    if (reference === state.rootThreadId || reference === '/root') return state.rootThreadId;
    const worker = this.archive.workers.find(
      item => item.native?.threadId === reference || item.native?.agentPath === reference,
    );
    if (!worker?.native) throw new Error('math_team_native_reference_unknown');
    return worker.native.threadId;
  }

  private target(target: unknown): string {
    const value = object(target);
    return this.resolve(text(value.kind === 'id' ? value.threadId : value.reference));
  }

  private route(
    request: NativeAgentControlRequest,
    lead: boolean,
  ): { threadId: string; mode?: 'queueOnly' | 'triggerTurn' } {
    if (nativeProcess) {
      return nativeProcess.teamSessionBinding({
        action: 'route',
        request,
        lead,
        root: this.treeBinding(),
        workers: this.archive.workers.flatMap(({ native }) =>
          native ? [{ threadId: native.threadId, agentPath: native.agentPath }] : [],
        ),
      }) as { threadId: string; mode?: 'queueOnly' | 'triggerTurn' };
    }
    const operation = request.operation;
    if (operation === 'interrupt' && !lead) throw new Error('math_team_lead_operation_required');
    const threadId = this.target(request.payload.target);
    const root = this.archive.nativeControl!.rootThreadId;
    if (operation === 'resolve') return { threadId };
    if (operation === 'interrupt') {
      if (threadId === request.threadId || threadId === root)
        throw new Error('math_team_native_interrupt_root_or_self');
      return { threadId };
    }
    const input = object(request.payload.input);
    if (input.kind !== 'message') throw new Error('math_team_native_message_required');
    if (threadId === request.threadId) throw new Error('math_team_message_self_addressed');
    if (input.mode === 'queueOnly') return { threadId, mode: 'queueOnly' };
    if (input.mode !== 'triggerTurn') throw new Error('math_team_native_message_mode_invalid');
    if (!lead) throw new Error('math_team_lead_operation_required');
    if (threadId === root) throw new Error('math_team_native_followup_root');
    return { threadId, mode: 'triggerTurn' };
  }

  private inOrder<T>(threadId: string, operation: () => Promise<T>): Promise<T> {
    const prior = this.ordered.get(threadId) ?? Promise.resolve();
    const apply = prior.catch(() => {}).then(operation);
    this.ordered.set(threadId, apply);
    void apply
      .finally(() => {
        if (this.ordered.get(threadId) === apply) this.ordered.delete(threadId);
      })
      .catch(() => {});
    return apply;
  }

  private refresh(threadId: string, connection: NativeAgentControlConnection) {
    const info = connection.info;
    if (!info) return;
    const state = this.archive.nativeControl;
    if (nativeProcess && state) {
      const child =
        threadId === state.rootThreadId
          ? undefined
          : this.archive.workers.find(worker => worker.native?.threadId === threadId)?.native;
      const current = nativeProcess.teamSessionBinding({
        action: 'bind',
        thread: threadId,
        info,
        root: this.treeBinding(),
        child: child && { agentPath: child.agentPath },
        status: child ? child.status : state.rootAgent?.status,
      }) as Json;
      if (threadId === state.rootThreadId) {
        state.rootAgent = current;
        state.rootConfigSnapshot = object(info.configSnapshot);
      } else {
        const worker = this.workerByThread(threadId).native!;
        worker.agent = current;
        worker.configSnapshot = object(info.configSnapshot);
      }
      return;
    }
    const agent = object(info.agent),
      actualId = text(agent.threadId);
    if (!this.archive.nativeControl || actualId !== threadId || info.sessionId !== this.archive.nativeControl.sessionId)
      throw new Error('math_team_native_start_identity_changed');
    const configSnapshot = object(info.configSnapshot);
    if (threadId === this.archive.nativeControl.rootThreadId) {
      this.archive.nativeControl.rootAgent = {
        ...agent,
        status: this.archive.nativeControl.rootAgent?.status ?? agent.status,
      };
      this.archive.nativeControl.rootConfigSnapshot = configSnapshot;
    } else {
      const native = this.workerByThread(threadId).native!;
      if (object(agent.metadata).agentPath !== native.agentPath) throw new Error('math_team_native_start_path_changed');
      native.agent = { ...agent, status: native.status ?? native.agent?.status ?? agent.status };
      native.configSnapshot = configSnapshot;
    }
  }

  accepted(
    worker: AgentTeamWorker,
    session: { nativeAgentControl?: NativeAgentControlConnection },
    turnId: string,
  ): NativeTeamAcceptedChild {
    const native = worker.native!,
      connection = session.nativeAgentControl;
    if (!connection) throw new Error('math_team_native_backend_required');
    if (this.connection(native.threadId) !== connection) throw new Error('math_team_native_child_not_bound');
    this.refresh(native.threadId, connection);
    if (!native.agent || !native.configSnapshot) throw new Error('math_team_native_child_not_bound');
    native.turnId = turnId;
    native.submissionId = turnId;
    native.status = native.lastOutcome?.turnId === turnId ? native.lastOutcome.status : 'running';
    native.agent = { ...native.agent, status: native.status };
    this.save();
    return { agent: native.agent, configSnapshot: native.configSnapshot, submissionId: turnId };
  }

  connection(threadId: string) {
    const active = this.connections.get(threadId);
    return active?.bound ? active.connection : undefined;
  }

  /** A confirmed stopped process is distinct from a native turn completion or a proof delivery. */
  writerStopped(actor: string, source: 'writer-stop' | 'recovery-process-check' = 'writer-stop') {
    const state = this.archive.nativeControl;
    if (!state) return;
    if (actor === 'lead') {
      state.rootWriterStop = { source, at: Date.now() };
      if (state.rootAgent && (state.rootAgent.status === 'running' || state.rootAgent.status === 'pending_init'))
        state.rootAgent = { ...state.rootAgent, status: 'shutdown' };
    } else {
      const native = this.worker(actor).native!;
      native.writerStop = { source, at: Date.now(), ...(native.turnId ? { turnId: native.turnId } : {}) };
      if (native.status === undefined || native.status === 'running' || native.status === 'pending_init') {
        native.status = 'shutdown';
        if (native.agent) native.agent = { ...native.agent, status: 'shutdown' };
      }
    }
    this.save();
  }

  /** A null sender denotes the host; member names, including "host", retain their identity. */
  async advisory(from: string | null, to: string, message: string, hostEventSequence?: number): Promise<void> {
    if (from === to || !this.archive.nativeControl) return;
    const sender =
      from === null
        ? null
        : from === 'lead'
          ? this.archive.nativeControl.rootThreadId
          : this.worker(from).native!.threadId;
    const recipient = to === 'lead' ? this.archive.nativeControl.rootThreadId : this.worker(to).native!.threadId;
    await this.queue(sender, recipient, { kind: 'plaintext', text: message }, 'advisory', hostEventSequence);
  }

  private async queue(
    sender: string | null,
    recipient: string,
    message: Json,
    kind: 'advisory' | 'discussion' | 'completion' = 'advisory',
    hostEventSequence?: number,
    record?: (id: string) => void,
  ): Promise<string> {
    const id = crypto.randomUUID(),
      author = sender === null ? '/morpheus' : this.identity(sender).path,
      target = this.identity(recipient).path;
    const member =
      kind === 'discussion' && sender && sender !== this.archive.nativeControl!.rootThreadId
        ? this.workerByThread(sender)
        : undefined;
    this.archive.nativeControl!.mailbox.push({
      id,
      threadId: recipient,
      author,
      recipient: target,
      ...(kind === 'completion' ? { communication: message } : { message }),
      status: 'queued',
      ...(hostEventSequence === undefined ? {} : { hostEventSequence }),
      ...(kind === 'discussion'
        ? { sentAt: Date.now(), originTaskId: member?.tasks.find(task => task.status === 'running')?.id }
        : {}),
    });
    this.mailbox?.queue(recipient);
    // Save the operation response with the queued message. On restart its caller can
    // recover the same submission ID even if the original socket acknowledgment was lost.
    record?.(id);
    this.save();
    await this.flush(recipient);
    return id;
  }

  private async flush(threadId: string): Promise<void> {
    const prior = this.flushing.get(threadId);
    if (prior) {
      await prior;
      return this.flush(threadId);
    }
    const state = this.archive.nativeControl;
    if (!this.connection(threadId) || !state) return;
    const indices = this.mailbox?.queued(threadId);
    const queued = indices
      ? indices.map(i => state.mailbox[i]!)
      : state.mailbox.filter(item => item.threadId === threadId && item.status === 'queued');
    if (!queued.length) return;
    const apply = (async () => {
      try {
        await this.update(
          threadId,
          {
            mailbox: queued.map(({ id, author, recipient, message, communication }) => ({
              id,
              author,
              recipient,
              ...(communication ? { communication } : { message }),
            })),
          },
          queued,
          indices,
        );
      } catch {
        // update() marks mail uncertain at handoff. A disconnect before handoff leaves it queued for the next bind.
      }
    })();
    this.flushing.set(threadId, apply);
    try {
      await apply;
    } finally {
      this.flushing.delete(threadId);
    }
  }

  private async update(
    threadId: string,
    fields: Json,
    mail: NonNullable<AgentTeamState['nativeControl']>['mailbox'] = [],
    indices: number[] = [],
  ): Promise<void> {
    const previous = this.updates.get(threadId) ?? Promise.resolve();
    const apply = previous
      .catch(() => {})
      .then(async () => {
        const state = this.archive.nativeControl!,
          connection = this.connection(threadId);
        if (!connection) throw new Error('math_team_native_runtime_unloaded');
        const sequence = this.mailbox ? this.mailbox.handoff(threadId, indices) : state.sequence + 1;
        state.sequence = sequence;
        // Persist uncertain ownership before handing off bytes: a crash cannot replay an accepted update.
        for (const item of mail) {
          item.sequence = sequence;
          item.status = 'uncertain';
        }
        this.save();
        const response = await connection.update({ sessionId: state.sessionId, threadId, sequence, ...fields });
        if (this.mailbox)
          this.mailbox.confirm(
            threadId,
            sequence,
            response.acceptedSequence ?? null,
            this.connection(threadId) === connection,
            indices,
          );
        else {
          if (response.acceptedSequence !== sequence) throw new Error('math_team_native_mailbox_ack_changed');
          if (this.connection(threadId) !== connection) throw new Error('math_team_native_runtime_unloaded');
        }
        for (const item of mail) item.status = 'accepted';
        if (mail.length) this.save();
      });
    this.updates.set(threadId, apply);
    try {
      await apply;
    } finally {
      if (this.updates.get(threadId) === apply) this.updates.delete(threadId);
    }
  }

  private snapshot(threadId: string): Json {
    const state = this.archive.nativeControl!,
      connection = this.connection(threadId);
    if (connection) this.refresh(threadId, connection);
    const native = threadId === state.rootThreadId ? undefined : this.workerByThread(threadId).native!;
    const agent = native ? native.agent : state.rootAgent;
    if (connection && agent)
      return { kind: 'loaded', agent, configSnapshot: native?.configSnapshot ?? state.rootConfigSnapshot };
    return {
      kind: 'unloaded',
      metadata: agent
        ? object(agent.metadata)
        : {
            agentId: threadId,
            agentPath: this.identity(threadId).path,
            agentNickname: null,
            agentRole: null,
          },
    };
  }

  private async request(
    actor: string,
    request: NativeAgentControlRequest,
    connection: NativeAgentControlConnection,
    signal: AbortSignal,
  ): Promise<Json> {
    const payload = request.payload;
    if (request.operation === 'attach') {
      const threadId = text(payload.threadId),
        proposedSessionId = text(payload.sessionId);
      let sessionId = proposedSessionId;
      if (nativeProcess) {
        const child = actor === 'lead' ? undefined : this.worker(actor).native!;
        sessionId = nativeProcess.teamSessionBinding({
          action: 'attach',
          lead: actor === 'lead',
          request,
          root: this.treeBinding(),
          child: child && { threadId: child.threadId, sessionId: child.sessionId },
        }) as string;
      } else {
        if (request.threadId !== threadId || request.sessionId !== proposedSessionId)
          return Promise.reject(new Error('math_team_native_attach_identity_changed'));
        if (actor === 'lead') {
          if (
            threadId !== sessionId ||
            (this.archive.nativeControl &&
              (this.archive.nativeControl.sessionId !== sessionId ||
                this.archive.nativeControl.rootThreadId !== threadId))
          )
            return Promise.reject(new Error('math_team_native_tree_changed'));
        } else {
          const native = this.worker(actor).native!;
          if (
            native.threadId !== threadId ||
            (native.sessionId !== proposedSessionId && proposedSessionId !== threadId)
          )
            return Promise.reject(new Error('math_team_native_attach_identity_changed'));
          sessionId = native.sessionId;
        }
      }
      if (actor === 'lead')
        this.archive.nativeControl ??= { sessionId, rootThreadId: threadId, sequence: 0, mailbox: [] };
      const active = this.connections.get(threadId);
      if (active?.connection !== connection) {
        if (active) this.detach(threadId);
        this.connections.set(threadId, { connection, bound: false });
      }
      this.save();
      return Promise.resolve({ result: { sessionId } });
    }
    const expected = actor === 'lead' ? this.archive.nativeControl?.rootThreadId : this.worker(actor).native!.threadId;
    const connected = Boolean(expected && this.connections.get(expected)?.connection === connection);
    let readOnly: boolean;
    if (nativeProcess)
      readOnly =
        nativeProcess.teamSessionBinding({
          action: 'request',
          expected,
          connected,
          request,
          root: this.treeBinding(),
        }) === 'read';
    else {
      if (
        !connected ||
        request.threadId !== expected ||
        request.sessionId !== this.archive.nativeControl?.sessionId ||
        (payload.caller !== undefined && payload.caller !== expected)
      )
        throw new Error('math_team_native_caller_changed');
      readOnly = ['resolve', 'list', 'childPaths', 'recordUsage', 'releaseTurn'].includes(request.operation);
    }
    this.refresh(expected!, connection);
    if (readOnly) return this.perform(actor, request, signal).then(result => ({ result }));
    const key = 'native:' + request.operationId;
    const digest = mathDigest(canonicalMathJson([request.sessionId, expected, request.operation, payload]));
    const receipt = this.operations.get(key);
    const pending = this.pending.get(key);
    if (nativeProcess) {
      const replay = nativeProcess.teamSessionBinding({
        action: 'replay',
        recorded: receipt?.digest,
        pending: pending?.digest,
        digest,
      });
      if (replay === 'recorded') return Promise.resolve(object(receipt!.result));
      if (replay === 'pending') return pending!.promise;
    } else {
      if (pending)
        return pending.digest === digest ? pending.promise : Promise.reject(new Error('math_team_call_changed'));
      if (receipt)
        return receipt.digest !== digest
          ? Promise.reject(new Error('math_team_call_changed'))
          : Promise.resolve(object(receipt.result));
    }
    const operation =
      request.operation === 'spawn'
        ? this.spawn(actor, request, digest, signal)
        : this.perform(actor, request, signal, result => this.operations.append({ key, digest, result: { result } }));
    const apply = operation
      .then(result => {
        const response = { result };
        if (!this.operations.get(key)) {
          this.operations.append({ key, digest, result: response });
          this.save();
        }
        return response;
      })
      .finally(() => this.pending.delete(key));
    this.pending.set(key, { promise: apply, digest });
    return apply;
  }

  private async spawn(actor: string, request: NativeAgentControlRequest, requestDigest: string, signal: AbortSignal) {
    if (actor !== 'lead') throw new Error('math_team_lead_operation_required');
    signal.throwIfAborted();
    if (nativeProcess) {
      const workers = this.archive.workers.flatMap(({ native }) =>
        native
          ? [
              {
                agentPath: native.agentPath,
                spawnOperationId: native.spawnOperationId,
                spawnRequestDigest: native.spawnRequestDigest,
                agent: native.agent,
                configSnapshot: native.configSnapshot,
                submissionId: native.submissionId,
              },
            ]
          : [],
      );
      const launch = nativeProcess.teamSessionBinding({
        action: 'spawn',
        request,
        workers,
        digest: requestDigest,
        thread: crypto.randomUUID(),
      }) as { action: 'reuse'; response: NativeTeamAcceptedChild } | { action: 'start'; input: NativeTeamSpawn };
      return launch.action === 'reuse' ? launch.response : this.lifecycle.spawn(launch.input, signal);
    }
    const { payload, threadId: caller } = request;
    const source = nativeSource(payload.source),
      agentPath = text(source.agent_path);
    if (!/^\/root\/[^/]+$/u.test(agentPath) || source.parent_thread_id !== caller)
      throw new Error('math_team_native_flat_team_required');
    const existing = this.archive.workers.find(worker => worker.native?.agentPath === agentPath);
    if (existing) {
      const native = existing.native!;
      if (native.spawnOperationId !== request.operationId) throw new Error('math_team_agent_exists');
      if (native.spawnRequestDigest !== requestDigest) throw new Error('math_team_call_changed');
      if (native.agent && native.configSnapshot && native.submissionId)
        return { agent: native.agent, configSnapshot: native.configSnapshot, submissionId: native.submissionId };
      throw new Error('math_team_native_spawn_unconfirmed');
    }
    const threadId = crypto.randomUUID(),
      input = object(payload.input),
      bootstrap = { ...object(payload.bootstrap), threadId };
    const initialInput = {
      author: this.identity(caller).path,
      input,
      startOptions: object(payload.startOptions ?? {}),
    };
    return this.lifecycle.spawn(
      {
        sessionId: request.sessionId,
        threadId,
        agentPath,
        parentThreadId: caller,
        operationId: request.operationId,
        requestDigest,
        bootstrap,
        initialInput,
        message: nativeTeamAssignmentMessage(input),
      },
      signal,
    );
  }

  private async perform(
    actor: string,
    request: NativeAgentControlRequest,
    signal: AbortSignal,
    record?: (result: Json) => void,
  ): Promise<Json> {
    const payload = request.payload,
      state = this.archive.nativeControl!,
      caller = request.threadId;
    const leadOnly = () => {
      if (actor !== 'lead') throw new Error('math_team_lead_operation_required');
    };
    switch (request.operation) {
      case 'resolve':
        return this.route(request, actor === 'lead');
      case 'send': {
        const { threadId: target, mode } = this.route(request, actor === 'lead');
        const input = object(payload.input);
        if (mode === 'queueOnly') {
          return this.inOrder(target, async () => {
            const snapshot = this.snapshot(target);
            const metadata = object(snapshot.kind === 'loaded' ? object(snapshot.agent).metadata : snapshot.metadata);
            const submissionId = await this.queue(caller, target, object(input.message), 'discussion', undefined, id =>
              record?.({ threadId: target, metadata, submissionId: id }),
            );
            return { threadId: target, metadata, submissionId };
          });
        }
        const result = await this.inOrder(target, () =>
          this.lifecycle.followup(
            this.workerByThread(target),
            {
              author: this.identity(caller).path,
              input,
              startOptions: object(payload.startOptions ?? {}),
            },
            signal,
          ),
        );
        return { threadId: target, metadata: object(result.agent.metadata), submissionId: result.submissionId };
      }
      case 'ensureChildLoaded': {
        if (payload.parent !== caller || actor !== 'lead') throw new Error('math_team_lead_operation_required');
        const child = this.workerByThread(text(payload.child));
        if (child.native!.parentThreadId !== caller) throw new Error('math_team_native_parent_changed');
        await this.inOrder(child.native!.threadId, () => this.lifecycle.load(child));
        return {};
      }
      case 'interrupt': {
        const { threadId: target } = this.route(request, actor === 'lead');
        return this.inOrder(target, async () => {
          const before = this.snapshot(target);
          await this.lifecycle.interrupt(this.workerByThread(target));
          return before;
        });
      }
      case 'list': {
        const prefix = payload.pathPrefix == null ? undefined : text(payload.pathPrefix);
        return {
          agents: [...this.connections.keys()]
            .filter(id => {
              if (!prefix) return true;
              const agentPath = this.identity(id).path;
              return agentPath === prefix || agentPath.startsWith(prefix + '/');
            })
            .flatMap(id => {
              const snapshot = this.snapshot(id);
              return snapshot.kind === 'loaded' ? [snapshot.agent] : [];
            }),
        };
      }
      case 'childPaths': {
        if (payload.parent !== caller) throw new Error('math_team_native_parent_changed');
        return {
          paths: this.archive.workers
            .filter(worker => worker.native?.parentThreadId === caller)
            .map(worker => worker.native!.agentPath)
            .sort(),
        };
      }
      case 'turnFinished': {
        const outcome = object(payload.outcome);
        const finishedThread = outcome.threadId ?? outcome.thread_id;
        if (finishedThread !== caller) throw new Error('math_team_native_turn_identity_changed');
        if (actor === 'lead') {
          if (state.rootAgent) state.rootAgent = { ...state.rootAgent, status: outcome.status };
        } else {
          const native = this.worker(actor).native!;
          const turnId = text(outcome.turnId ?? outcome.turn_id);
          if (!native.turnId || native.turnId === turnId) {
            native.lastOutcome = { turnId, status: outcome.status };
            native.status = outcome.status;
            if (native.agent) native.agent = { ...native.agent, status: outcome.status };
          }
          // Terminal output is a native advisory result, never a mathematical nomination.
          if (payload.completionMessage && typeof payload.completionMessage === 'object') {
            const parent = text(payload.parentThreadId);
            if (parent !== native.parentThreadId) throw new Error('math_team_native_parent_changed');
            await this.queue(caller, parent, object(payload.completionMessage), 'completion', undefined, () =>
              record?.({}),
            );
          }
        }
        this.save();
        return {};
      }
      case 'admitTurn':
        if (payload.threadId !== caller) throw new Error('math_team_native_turn_identity_changed');
        if (actor !== 'lead') this.lifecycle.admit(this.worker(actor), text(payload.turnId));
        else if (state.rootAgent) state.rootAgent = { ...state.rootAgent, status: 'running' };
        return { admitted: true };
      case 'releaseTurn':
        return {};
      case 'recordUsage':
        return {}; // Provider request receipts own accounting; no second charge or quota.
      case 'configUpdate': {
        leadOnly();
        for (const threadId of this.connections.keys())
          if (this.connection(threadId)) await this.update(threadId, { serviceTier: payload.serviceTier ?? null });
        this.save();
        return {};
      }
      default:
        throw new Error('math_team_native_operation_unknown:' + request.operation);
    }
  }
}
