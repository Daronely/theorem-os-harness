import { spawn, type ChildProcessByStdio } from 'node:child_process';
import type { Readable, Writable } from 'node:stream';
import { getSystemErrorName } from 'node:util';
import { constants as osConstants } from 'node:os';
import { nativeProcess } from '../math/nativeProcess';
import {
  closeMathProcess,
  confirmMathProcessStopped,
  trackMathProcessSession,
  watchMathProcessNamespace,
  type MathProcessStopReceipt,
} from '../math/mathProcess';
import type { HarnessProcessIdentity } from './harnessProcess';

export type CodexMessage = Record<string, unknown>;
export const codexObject = (value: unknown): CodexMessage => {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('math_codex_invalid_message');
  return value as CodexMessage;
};

/** One persistent Codex app-server; all protocol traffic stays on stdio. */
export class CodexRpc {
  private child?: ChildProcessByStdio<Writable | null, Readable | null, Readable>;
  private nativeChild?: InstanceType<NonNullable<typeof nativeProcess>['CodexChild']>;
  private readonly nativeInput?: InstanceType<NonNullable<typeof nativeProcess>['CodexStdin']>;
  private readonly requests = nativeProcess && new nativeProcess.CodexRequests();
  private nextId = 0;
  private pending = new Map<
    number,
    { method?: string; resolve: (result: CodexMessage) => void; reject: (error: Error) => void; cleanup: () => void }
  >();
  private readonly outputDrained: Promise<void>;
  private nativeOutput?: InstanceType<NonNullable<typeof nativeProcess>['CodexStdout']>;
  private failure?: Error;
  private closing?: Promise<void>;
  readonly processIdentity: Promise<HarnessProcessIdentity | undefined>;
  onNotification: (method: string, params: CodexMessage) => void = () => {};
  onRequest: (method: string, params: CodexMessage) => Promise<CodexMessage | undefined> = async () => undefined;
  onFailure: (error: Error) => void = () => {};

  constructor(
    executable: string,
    profile: string,
    environment: NodeJS.ProcessEnv = process.env,
    launch?: { command: string; args: string[]; inheritedFds?: readonly number[]; infoDescriptor?: number },
  ) {
    const extras: ('pipe' | number)[] = [...(launch?.inheritedFds ?? [])];
    if (launch?.infoDescriptor !== undefined) {
      if (launch.infoDescriptor !== extras.length + 3) throw new Error('math_harness_info_descriptor_invalid');
      extras.push('pipe');
    }
    const fail = (reason: string) => this.fail(new Error(`math_codex_transport_closed:${reason}`));
    const errorCode = (error: NodeJS.ErrnoException) =>
      /^[A-Z0-9_]{1,32}$/u.test(error.code ?? '') ? error.code : 'unknown';
    const receive = (line: Buffer) => {
      try {
        const message = codexObject(JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(line)));
        if (message.method !== undefined && typeof message.method !== 'string') throw new Error();
        if (message.method && message.id !== undefined) {
          // Only explicitly registered host tools are handled. Permission requests
          // and all other interactive calls still receive no grant.
          void Promise.resolve()
            .then(() => this.onRequest(message.method as string, codexObject(message.params ?? {})))
            .then(
              result =>
                this.write(
                  result === undefined
                    ? {
                        id: message.id,
                        error: {
                          code: -32601,
                          message: 'Interactive requests are unavailable in headless mathematics',
                        },
                      }
                    : { id: message.id, result },
                ),
              () =>
                this.write({
                  id: message.id,
                  error: { code: -32603, message: 'Headless tool request failed' },
                }),
            )
            .catch(() => {});
        } else if (message.method) {
          this.onNotification(message.method as string, codexObject(message.params ?? {}));
        } else {
          if (typeof message.id !== 'number') return;
          const call = this.pending.get(message.id);
          if (!call) return;
          const error = message.error ? codexObject(message.error) : undefined;
          const result = error ? undefined : codexObject(message.result ?? {});
          // A malformed reply above must fail this call along with the rest of the transport.
          const method = this.requests ? this.requests.take(message.id) : call.method;
          if (method == null) throw new Error('math_codex_untracked_request');
          this.pending.delete(message.id);
          call.cleanup();
          const code =
            typeof error?.code === 'number' && Number.isSafeInteger(error.code) ? error.code : 'invalid_code';
          const startup = method === 'thread/start' || method === 'initialize';
          const authFailure =
            startup &&
            (code === 401 ||
              code === 403 ||
              (typeof error?.message === 'string' &&
                /\b(?:authentication|unauthorized|forbidden|api[ _-]?key|credential(?:s)?|login required)\b/iu.test(
                  error.message,
                )));
          if (authFailure) call.reject(new Error('math_codex_authentication_failed'));
          else if (error) call.reject(new Error(`math_codex_rpc_failed:${code}:${method}`));
          else call.resolve(result!);
        }
      } catch {
        fail('invalid_frame');
      }
    };
    let parts: Buffer[] = [],
      bytes = 0;
    const onData = (chunk: Buffer) => {
      if (this.failure) return;
      let start = 0;
      while (start < chunk.length) {
        const newline = chunk.indexOf(10, start),
          end = newline < 0 ? chunk.length : newline;
        bytes += end - start;
        if (bytes > 8 * 1024 * 1024) {
          parts = [];
          fail('frame_too_large');
          return;
        }
        parts.push(chunk.subarray(start, end));
        if (newline < 0) break;
        const line = Buffer.concat(parts, bytes);
        parts = [];
        bytes = 0;
        receive(line);
        if (this.failure) return;
        start = newline + 1;
      }
    };
    let nativeIdentity: Promise<HarnessProcessIdentity> | undefined;
    let finishOutput = () => {};
    this.outputDrained = nativeProcess
      ? new Promise<void>(resolve => {
          finishOutput = resolve;
        })
      : Promise.resolve();
    try {
      this.nativeOutput =
        nativeProcess &&
        new nativeProcess.CodexStdout((frames, eof, tooLarge, errno) => {
          if (!this.child && !this.nativeChild) return;
          for (const frame of frames) {
            if (this.failure) break;
            receive(frame);
          }
          if (!eof) return;
          finishOutput();
          if (tooLarge) fail('frame_too_large');
          else if (errno) fail('stdout_error:code=' + getSystemErrorName(-errno));
          else void this.close();
        });
      this.nativeInput =
        nativeProcess &&
        new nativeProcess.CodexStdin(errno => {
          if (!this.closing)
            this.fail(new Error('math_codex_transport_closed:stdin_error:code=' + getSystemErrorName(-errno)));
        });
      const childEnvironment = { ...environment, CODEX_HOME: profile };
      if (nativeProcess && this.nativeInput && this.nativeOutput) {
        try {
          let onIdentity: ((result: { identity?: HarnessProcessIdentity; error?: string }) => void) | undefined;
          if (launch?.infoDescriptor !== undefined) {
            nativeIdentity = new Promise((resolve, reject) => {
              onIdentity = result =>
                result.identity
                  ? resolve(result.identity)
                  : reject(new Error(result.error ?? 'math_harness_process_identity_unavailable'));
            });
            void nativeIdentity.catch(() => {});
          }
          this.nativeChild = new nativeProcess.CodexChild(
            launch?.command ?? executable,
            childEnvironment,
            this.nativeInput,
            this.nativeOutput,
            (code, signal) => {
              const signame =
                signal &&
                Object.keys(osConstants.signals).find(
                  s => osConstants.signals[s as keyof typeof osConstants.signals] === signal,
                );
              void this.close();
              void this.outputDrained.then(() =>
                fail(`process_exit:code=${code ?? 'none'}:signal=${signame ?? 'none'}`),
              );
            },
            launch && {
              args: launch.args,
              descriptors: launch.inheritedFds ?? [],
              infoDescriptor: launch.infoDescriptor,
            },
            onIdentity,
          );
        } catch (cause) {
          const errno = /^math_codex_spawn_errno:(\d+)$/u.exec((cause as Error).message);
          if (errno)
            throw new Error('math_codex_transport_closed:spawn_error:code=' + getSystemErrorName(-Number(errno[1])));
          throw cause;
        }
      } else {
        this.child = spawn(launch?.command ?? executable, launch?.args ?? ['app-server', '--listen', 'stdio://'], {
          env: childEnvironment,
          stdio: [this.nativeInput?.childFd() ?? 'pipe', this.nativeOutput?.childFd() ?? 'pipe', 'pipe', ...extras],
          detached: process.platform !== 'win32',
        }) as ChildProcessByStdio<Writable | null, Readable | null, Readable>;
      }
    } catch (error) {
      this.nativeInput?.close();
      finishOutput();
      this.nativeOutput?.close();
      throw error;
    } finally {
      this.nativeInput?.spawned();
      this.nativeOutput?.spawned();
    }
    if (!this.child) {
      this.processIdentity = nativeIdentity ?? Promise.resolve(undefined);
      return;
    }
    trackMathProcessSession(this.child);
    const infoDescriptor = launch?.infoDescriptor;
    this.processIdentity =
      infoDescriptor === undefined ? Promise.resolve(undefined) : watchMathProcessNamespace(this.child, infoDescriptor);
    void this.processIdentity.catch(() => {});
    // Do not forward provider diagnostics, which can contain credentials or task text.
    this.child.stderr.resume();
    this.child.once('error', error => fail(`spawn_error:code=${errorCode(error)}`));
    // Descendants may retain the pipes after their parent exits. Reap the owned group,
    // while still draining its buffered usage/completion frames before the close event.
    this.child.once('exit', () => {
      void this.close();
    });
    this.child.once('close', (code, signal) => {
      void this.outputDrained.then(() => fail(`process_exit:code=${code ?? 'none'}:signal=${signal ?? 'none'}`));
    });
    this.child.stdin?.on('error', error => fail(`stdin_error:code=${errorCode(error)}`));
    // EOF ends the response transport even if its process is still alive. Let close
    // report the actual exit code after draining all frames, rather than racing it.
    this.child.stdout?.once('end', () => {
      void this.close();
    });
    this.child.stdout?.on('data', onData);
  }

  private fail(error: Error): void {
    if (this.failure) return;
    this.failure = error;
    const ids = this.requests ? this.requests.fail() : this.pending.keys();
    for (const id of ids) {
      const call = this.pending.get(id)!;
      call.cleanup();
      call.reject(error);
    }
    this.pending.clear();
    this.onFailure(error);
    // A lost reply leaves the remote turn's state unknown; no writer may outlive this transport.
    void this.close();
  }

  private write(message: CodexMessage): void {
    if (this.failure) throw this.failure;
    const json = JSON.stringify(message);
    if (this.nativeInput) this.nativeInput.write(json);
    else this.child!.stdin!.write(json + '\n');
  }

  request(method: string, params: CodexMessage, signal?: AbortSignal): Promise<CodexMessage> {
    if (this.failure) return Promise.reject(this.failure);
    if (signal?.aborted) return Promise.reject(signal.reason);
    // Continue draining buffered replies and usage, but never dispatch work to a closing writer.
    const id = this.requests ? this.requests.open(method) : this.closing ? null : ++this.nextId;
    if (id == null) return Promise.reject(new Error('math_codex_transport_closed:closing'));
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (!this.pending.has(id)) return;
        this.fail(new Error(`math_codex_rpc_timeout:${method}`));
      }, 120_000);
      const cleanup = () => {
        clearTimeout(timer);
        signal?.removeEventListener('abort', abort);
      };
      const retire = () => {
        cleanup();
        this.requests?.take(id);
        this.pending.delete(id);
      };
      const abort = () => {
        retire();
        reject(signal!.reason);
      };
      this.pending.set(id, { method: this.requests ? undefined : method, resolve, reject, cleanup });
      signal?.addEventListener('abort', abort, { once: true });
      try {
        this.write({ id, method, params });
      } catch (error) {
        retire();
        reject(error);
      }
    });
  }

  async initialize(experimental = false): Promise<void> {
    await this.request(
      'initialize',
      nativeProcess?.codexInitialize(experimental) ?? {
        clientInfo: { name: 'deepscientist-math', version: '0.1.0' },
        capabilities: experimental ? { experimentalApi: true } : null,
      },
    );
    this.write({ method: 'initialized' });
  }

  close(): Promise<void> {
    this.requests?.close();
    if (!this.closing) {
      this.closing = (this.nativeChild?.stop() ?? closeMathProcess(this.child!)).then(async () => {
        // A TERM handler may deliver the last usage and completion before it closes its stdio.
        this.nativeInput?.close();
        const fallback = this.nativeOutput && setTimeout(() => this.nativeOutput?.close(), 3000);
        try {
          await this.outputDrained;
        } finally {
          clearTimeout(fallback);
          this.nativeOutput?.close();
        }
      });
    }
    return this.closing;
  }
  async confirmStopped(): Promise<MathProcessStopReceipt> {
    const receipt = await (this.nativeChild?.confirm() ?? confirmMathProcessStopped(this.child!));
    if (receipt.status !== 'stopped') return receipt;
    try {
      // An isolated writer must have reported its identity even on a clean launcher exit.
      await this.processIdentity;
      return receipt;
    } catch {
      return { status: 'unconfirmed', reason: 'process-identity-unavailable' };
    }
  }
}
