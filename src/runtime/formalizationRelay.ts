import fs from 'node:fs';
import path from 'node:path';
import { randomBytes, randomUUID, timingSafeEqual } from 'node:crypto';
import { once } from 'node:events';
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import { isIP, type AddressInfo } from 'node:net';
import { parse as parseToml } from 'smol-toml';
import { createParser } from 'eventsource-parser';
import { nativeProcess } from '../math/nativeProcess';
import { assertMathCanonicalPath } from '../math/paths';
import { mathDigest } from '../math/mathRuntimeIo';
import { referenceResponsesAdmissionError } from './responsesAdmissionReference';
import { runMathProcess } from '../math/mathProcess';
import { SUB2API_PROVIDER } from './sub2api';
import { sub2apiHttp, type RelayFetch, type RelayRequestInit } from './sub2apiHttp';
import {
  normalizeModelRequestUsage,
  type ModelRequestAdmission,
  type ModelRequestGate,
  type ModelRequestReceipt,
  type ModelRequestMissingReason,
} from './modelRequest';

const HTTP_HOST = 'formalization-relay.local';
const ROUTE = '/v1/responses';
const ENDPOINT = SUB2API_PROVIDER.baseUrl + '/responses';
const MAX_REQUEST_BYTES = 8 * 1024 * 1024;
const MAX_CREDENTIAL_BYTES = 8192;
const MAX_ACTIVE_REQUESTS = 8;
const MAX_USAGE_EVENT_BYTES = 2 * 1024 * 1024;

/** Older Codex versions use a session ID as the thread ID. Current teams share
 * a root session while each member has a distinct thread. */
function nativeRequestThread(body: Record<string, unknown>, request: IncomingMessage): string | undefined {
  const metadata =
    body.client_metadata && typeof body.client_metadata === 'object' && !Array.isArray(body.client_metadata)
      ? (body.client_metadata as Record<string, unknown>)
      : {};
  const sessions: unknown[] = [metadata.session_id, request.headers.session_id, request.headers['session-id']];
  const threads: unknown[] = [metadata.thread_id, request.headers['thread-id'], request.headers['x-codex-thread-id']];
  for (const raw of [metadata['x-codex-turn-metadata'], request.headers['x-codex-turn-metadata']]) {
    if (raw === undefined) continue;
    if (typeof raw !== 'string' || raw.length > 16_384) return;
    try {
      const parsed: unknown = JSON.parse(raw);
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        if ('session_id' in parsed) sessions.push(parsed.session_id);
        if ('thread_id' in parsed) threads.push(parsed.thread_id);
      }
    } catch {
      return;
    }
  }
  const unique = (values: unknown[]) => new Set(values.filter(value => value !== undefined && value !== null));
  const sessionIds = unique(sessions),
    threadIds = unique(threads);
  if (
    sessionIds.size > 1 ||
    threadIds.size > 1 ||
    [...sessionIds, ...threadIds].some(value => typeof value !== 'string' || !/^[A-Za-z0-9_.:-]{1,128}$/u.test(value))
  )
    return;
  return [...threadIds, ...sessionIds][0] as string | undefined;
}

/** Observe the existing Responses wire stream without changing its bytes or accepting model claims. */
export function responseUsageObserver(streaming: boolean, onProgress?: () => void) {
  if (nativeProcess) {
    const observer = new nativeProcess.ResponseUsageObserver(streaming);
    return {
      accept(chunk: Uint8Array) {
        const count = observer.accept(chunk);
        if (onProgress) for (let index = 0; index < count; index++) onProgress();
      },
      finish(failure?: ModelRequestMissingReason): ModelRequestReceipt {
        const receipt = observer.finish(failure);
        return { usage: receipt.usage, providerRequestId: receipt.providerRequestId, ...receipt };
      },
      get terminal() {
        return observer.terminal;
      },
    };
  }
  let usage: ModelRequestReceipt['usage'],
    outcome: ModelRequestReceipt['outcome'],
    providerRequestId: string | undefined;
  let terminal = false,
    invalid = false,
    limited = false,
    pendingBytes = 0;
  const chunks: Uint8Array[] = [],
    decoder = new TextDecoder('utf-8', { fatal: true });
  const inspect = (value: unknown) => {
    if (!value || typeof value !== 'object') return;
    const event = value as Record<string, any>;
    // Status events and SSE keepalives do not tell us the model produced output.
    if (streaming && typeof event.type === 'string' && /^response\..+\.(?:added|delta|done)$/u.test(event.type))
      onProgress?.();
    const response = streaming ? event.response : event;
    const status = streaming
      ? (
          {
            'response.completed': 'completed',
            'response.incomplete': 'incomplete',
            'response.failed': 'failed',
            'response.cancelled': 'cancelled',
          } as Record<string, string>
        )[event.type]
      : response.status;
    if (!status || !['completed', 'incomplete', 'failed', 'cancelled'].includes(status)) return;
    terminal = true;
    outcome = status === 'cancelled' ? 'cancelled' : status === 'failed' ? 'failed' : 'completed';
    if (!response || typeof response !== 'object') {
      invalid = true;
      return;
    }
    if (typeof response.id === 'string' && response.id.length <= 1024) providerRequestId = response.id;
    if (response.usage === undefined || response.usage === null) return;
    const reported = response.usage;
    const parsed = normalizeModelRequestUsage({
      inputTokens: reported.input_tokens,
      outputTokens: reported.output_tokens,
      totalTokens: reported.total_tokens,
      ...(reported.input_tokens_details?.cached_tokens === undefined
        ? {}
        : { cachedInputTokens: reported.input_tokens_details.cached_tokens }),
      ...(reported.output_tokens_details?.reasoning_tokens === undefined
        ? {}
        : { reasoningOutputTokens: reported.output_tokens_details.reasoning_tokens }),
    });
    if (!parsed || (usage && JSON.stringify(usage) !== JSON.stringify(parsed))) invalid = true;
    else usage = parsed;
  };
  const parser = createParser({
    onEvent: event => {
      pendingBytes = 0;
      if (event.data === '[DONE]') return;
      try {
        inspect(JSON.parse(event.data));
      } catch {
        invalid = true;
      }
    },
    onError: () => {
      invalid = true;
    },
  });
  const accept = (chunk: Uint8Array) => {
    if (limited) return;
    try {
      if (!streaming) {
        pendingBytes += chunk.byteLength;
        if (pendingBytes > MAX_USAGE_EVENT_BYTES) {
          limited = true;
          chunks.length = 0;
          return;
        }
        chunks.push(Buffer.from(chunk));
        return;
      }
      for (let offset = 0; offset < chunk.byteLength; offset += 32 * 1024) {
        const slice = chunk.subarray(offset, offset + 32 * 1024);
        pendingBytes += slice.byteLength;
        if (pendingBytes > MAX_USAGE_EVENT_BYTES) {
          limited = true;
          return;
        }
        parser.feed(decoder.decode(slice, { stream: true }));
      }
    } catch {
      invalid = true;
    }
  };
  const finish = (failure?: ModelRequestMissingReason): ModelRequestReceipt => {
    if (!limited)
      try {
        if (streaming) parser.feed(decoder.decode());
        else inspect(JSON.parse(Buffer.concat(chunks).toString('utf8')));
      } catch {
        invalid = true;
      }
    const complete = terminal && usage !== undefined && !invalid && !limited;
    return {
      usage,
      complete,
      providerRequestId,
      outcome: outcome ?? (failure === 'request-cancelled' ? 'cancelled' : 'failed'),
      ...(!complete
        ? {
            missingReason: limited
              ? 'unknown'
              : invalid
                ? 'provider-usage-invalid'
                : (failure ?? (terminal ? 'provider-usage-missing' : 'response-not-terminal')),
          }
        : {}),
    };
  };
  return {
    accept,
    finish,
    get terminal() {
      return terminal;
    },
  };
}

export class RelayError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
  ) {
    super(code);
  }
}
const upstreamIdleTimeout = new RelayError(504, 'upstream_request_timeout');
type AuthCommand = { command: string; args: string[]; timeoutMs: number; refreshMs: number };
type Profile = { providerId: 'sub2api' | 'web_provider'; endpoint: string; envKey?: string; command?: AuthCommand };

function admitNativeResponsesJson(json: string, model: string, effort: string, outputSchema?: Record<string, unknown>) {
  const error = nativeProcess!.responsesAdmissionError(
    json,
    model,
    effort,
    outputSchema && JSON.stringify(outputSchema),
  );
  if (error) throw new RelayError(400, error);
}

export function admitResponsesRequest(
  body: Record<string, unknown>,
  model: string,
  effort: string,
  outputSchema?: Record<string, unknown>,
): void {
  if (nativeProcess) return admitNativeResponsesJson(JSON.stringify(body), model, effort, outputSchema);
  const error = referenceResponsesAdmissionError(body, model, effort, outputSchema);
  if (error) throw new RelayError(400, error);
}

export type FormalizationRelayReceipt = Readonly<{
  schema: 'theoremos.formalization-relay.v1';
  providerId: 'sub2api' | 'web_provider';
  wireApi: 'responses' | 'anthropic-messages' | 'chat-completions';
  endpoint: string;
  model: string;
  effort: string;
  transport: 'unix-http' | 'loopback-http';
  httpHost: string;
  credentialLocation: 'host-only';
  credentialSource: 'environment' | 'auth-command';
}>;
export type FormalizationRelay = Readonly<{
  socketPath?: string;
  baseUrl?: string;
  /** Disposable role capability; this is never the upstream credential. */
  apiKey: string;
  httpHost: string;
  route: string;
  receipt: FormalizationRelayReceipt;
  close: () => Promise<void>;
}>;

/** Trusted native dialect policy. Authentication, transport, redaction and settlement
 * remain in this relay; adapters only select a frozen endpoint and inline protocol. */
export type NativeRelayProtocol = Readonly<{
  endpoint: string;
  envKey: string;
  wireApi: FormalizationRelayReceipt['wireApi'];
  route: string;
  routes?: readonly string[];
  authHeader?: 'x-api-key';
  upstreamAuthHeader?: 'authorization' | 'x-api-key';
  headers?: Readonly<Record<string, string>>;
  /** Upstream endpoint per admitted route; unlisted routes use `endpoint`. */
  routeEndpoints?: Readonly<Record<string, string>>;
  /** Lower-case request headers copied upstream after validation; never credentials or transport headers. */
  forwardHeaders?: readonly string[];
  /** Return bounded, redacted JSON provider errors so the native client keeps its own diagnostics. */
  forwardUpstreamErrors?: boolean;
  /** Request body cap; long native research conversations exceed the 8 MiB host-role default. */
  maxRequestBytes?: number;
  admit: (body: Record<string, unknown>, route: string) => Record<string, unknown>;
  observe: (streaming: boolean) => ReturnType<typeof responseUsageObserver>;
}>;

function readProfile(directory: string, model: string, loopback: boolean): Profile {
  try {
    if (!path.isAbsolute(directory)) throw new Error();
    const file = path.join(directory, 'config.toml'),
      stat = fs.statSync(file);
    if (!stat.isFile() || stat.size > 128 * 1024) throw new Error();
    const config = parseToml(fs.readFileSync(file, 'utf8')) as Record<string, any>;
    const providerId = config.model_provider;
    if (!['sub2api', 'web_provider'].includes(providerId) || config.model !== model) throw new Error();
    const provider = config.model_providers?.[providerId];
    if (
      !provider ||
      provider.wire_api !== 'responses' ||
      provider.requires_openai_auth === true ||
      provider.experimental_bearer_token !== undefined ||
      provider.http_headers !== undefined ||
      provider.env_http_headers !== undefined ||
      provider.query_params !== undefined
    )
      throw new Error();
    if (providerId === 'web_provider') {
      const url = new URL(provider.base_url);
      const [first, second] = url.hostname.split('.').map(Number);
      const privateIPv4 =
        isIP(url.hostname) === 4 &&
        (first === 10 || (first === 172 && second >= 16 && second <= 31) || (first === 192 && second === 168));
      const internalHttp =
        loopback && url.protocol === 'http:' && (url.hostname === 'host.docker.internal' || privateIPv4);
      if (
        (url.protocol !== 'https:' && !internalHttp) ||
        url.username ||
        url.password ||
        url.search ||
        url.hash ||
        provider.env_key !== 'THEOREMOS_PROVIDER_API_KEY' ||
        provider.auth !== undefined ||
        !/^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/u.test(model)
      )
        throw new Error();
      return { providerId, endpoint: url.href.replace(/\/$/u, '') + '/responses', envKey: provider.env_key };
    }
    if (model !== SUB2API_PROVIDER.defaultModel || provider.base_url !== SUB2API_PROVIDER.baseUrl) throw new Error();
    if (provider.env_key !== undefined) {
      if (provider.auth !== undefined || provider.env_key !== SUB2API_PROVIDER.apiKeyEnvironment) throw new Error();
      return { providerId, endpoint: ENDPOINT, envKey: provider.env_key };
    }
    const auth = provider.auth;
    if (
      !auth ||
      typeof auth !== 'object' ||
      typeof auth.command !== 'string' ||
      !path.isAbsolute(auth.command) ||
      !Array.isArray(auth.args) ||
      auth.args.length > 32 ||
      !auth.args.every((arg: unknown) => typeof arg === 'string' && arg.length <= 8192 && !arg.includes('\0'))
    )
      throw new Error();
    const timeoutMs = auth.timeout_ms ?? 5000,
      refreshMs = auth.refresh_interval_ms ?? 300000;
    if (
      !Number.isSafeInteger(timeoutMs) ||
      timeoutMs < 1 ||
      timeoutMs > 10000 ||
      !Number.isSafeInteger(refreshMs) ||
      refreshMs < 1 ||
      refreshMs > 86400000
    )
      throw new Error();
    return {
      providerId,
      endpoint: ENDPOINT,
      command: { command: auth.command, args: [...auth.args], timeoutMs, refreshMs },
    };
  } catch {
    throw new Error('formalization_relay_profile_unsupported');
  }
}

function credential(value: unknown): string {
  // Current Codex auth commands return a plain bearer token, not JSON.
  if (typeof value !== 'string' || Buffer.byteLength(value) > MAX_CREDENTIAL_BYTES)
    throw new RelayError(502, 'host_credential_unavailable');
  const key = value.trim();
  if (!key || !/^[A-Za-z0-9._~+/-]+=*$/u.test(key)) throw new RelayError(502, 'host_credential_unavailable');
  return key;
}

function errorResponse(response: ServerResponse, status: number, code: string): void {
  if (response.destroyed) return;
  if (response.headersSent) {
    response.destroy();
    return;
  }
  response.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store', Connection: 'close' });
  response.end(JSON.stringify({ error: { type: 'formalization_relay_error', code, message: code } }));
}

async function readRequest(
  request: IncomingMessage,
  limit = MAX_REQUEST_BYTES,
): Promise<{ body: Record<string, unknown>; json: string }> {
  if (request.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json')
    throw new RelayError(415, 'expected_json_request');
  if (request.headers['content-encoding'] && request.headers['content-encoding'] !== 'identity')
    throw new RelayError(415, 'unsupported_content_encoding');
  const length = request.headers['content-length'];
  if (length && (!/^\d+$/u.test(length) || Number(length) > limit)) throw new RelayError(413, 'request_too_large');
  const chunks: Buffer[] = [];
  let bytes = 0;
  for await (const chunk of request) {
    const buffer = Buffer.from(chunk);
    bytes += buffer.length;
    if (bytes > limit) throw new RelayError(413, 'request_too_large');
    chunks.push(buffer);
  }
  try {
    const json = new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(chunks));
    const value = JSON.parse(json);
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error();
    return { body: value, json };
  } catch {
    throw new RelayError(400, 'invalid_request_json');
  }
}

/** Bound retained bytes and redact the host token even when split across stream chunks. */
function redactor(secret: string) {
  const needle = Buffer.from(secret),
    replacement = Buffer.from('[redacted]');
  let pending = Buffer.alloc(0);
  return (chunk: Uint8Array | undefined): Buffer[] => {
    if (chunk) pending = Buffer.concat([pending, chunk]);
    const output: Buffer[] = [];
    let position: number;
    while ((position = pending.indexOf(needle)) >= 0) {
      if (position) output.push(pending.subarray(0, position));
      output.push(replacement);
      pending = pending.subarray(position + needle.length);
    }
    const safe = chunk ? Math.max(0, pending.length - needle.length + 1) : pending.length;
    if (safe) {
      output.push(pending.subarray(0, safe));
      pending = Buffer.from(pending.subarray(safe));
    }
    return output;
  };
}

const FORWARDABLE_HEADER = /^(?:anthropic-(?:version|beta)|openai-beta)$/u;
const MAX_FORWARDED_ERROR_BYTES = 64 * 1024;

function forwardedHeaders(request: IncomingMessage, names: readonly string[] = []): Record<string, string> {
  const headers: Record<string, string> = {};
  for (const name of names) {
    if (!FORWARDABLE_HEADER.test(name)) throw new RelayError(500, 'relay_header_policy_invalid');
    const value = request.headers[name];
    if (value === undefined) continue;
    if (typeof value !== 'string' || value.length > 4096 || !/^[\x20-\x7e]*$/u.test(value))
      throw new RelayError(400, 'invalid_forwarded_header');
    headers[name] = value;
  }
  return headers;
}

/** Forward one bounded JSON error body; anything else falls back to the relay's own error. */
async function forwardUpstreamError(
  upstream: Response,
  response: ServerResponse,
  status: number,
  key: string,
  signal: AbortSignal,
): Promise<boolean> {
  const contentType = upstream.headers.get('content-type')?.split(';')[0].trim().toLowerCase();
  if (contentType !== 'application/json' || !upstream.body) return false;
  const reader = upstream.body.getReader(),
    chunks: Uint8Array[] = [];
  let bytes = 0;
  try {
    for (;;) {
      const chunk = await reader.read();
      signal.throwIfAborted();
      if (chunk.done) break;
      bytes += chunk.value.byteLength;
      if (bytes > MAX_FORWARDED_ERROR_BYTES) return false;
      chunks.push(chunk.value);
    }
  } finally {
    await reader.cancel().catch(() => {});
  }
  const filter = redactor(key),
    body = Buffer.concat([...filter(Buffer.concat(chunks)), ...filter(undefined)]);
  try {
    JSON.parse(body.toString('utf8'));
  } catch {
    return false;
  }
  if (response.destroyed || response.headersSent) return true;
  const retry = ['retry-after', 'retry-after-ms', 'x-should-retry'].flatMap(name => {
    const value = upstream.headers.get(name);
    return value && value.length <= 64 && /^[\x20-\x7e]*$/u.test(value) ? [[name, value]] : [];
  });
  response.writeHead(status, {
    ...Object.fromEntries(retry),
    'Content-Type': 'application/json',
    'Cache-Control': 'no-store',
    Connection: 'close',
  });
  response.end(body);
  return true;
}

/**
 * Host-only credential relay for one isolated formalization role. It exposes a Unix HTTP
 * socket, never arbitrary networking. The trusted sandbox helper must set Host to httpHost.
 * The host may set a request deadline or an idle limit on upstream model output.
 */
export async function startFormalizationRelay(input: {
  socketPath?: string;
  transport?: 'unix-http' | 'loopback-http';
  profile: string;
  model: string;
  effort: string;
  outputSchema?: Record<string, unknown>;
  env?: NodeJS.ProcessEnv;
  signal?: AbortSignal;
  timeoutMs?: number;
  upstreamIdleTimeoutMs?: number;
  requestGate?: ModelRequestGate;
  onUsageIncomplete?: () => void;
  native?: NativeRelayProtocol;
}): Promise<FormalizationRelay> {
  const loopback = input.transport === 'loopback-http';
  const profile: Profile = input.native
    ? { providerId: 'web_provider', endpoint: input.native.endpoint, envKey: input.native.envKey }
    : readProfile(input.profile, input.model, loopback);
  const fetchUpstream: RelayFetch =
    profile.providerId === 'sub2api' && nativeProcess
      ? sub2apiHttp(Number(new URL(ENDPOINT).port))
      : (endpoint, init) => globalThis.fetch(endpoint, init);
  const efforts = input.native
    ? ['none', 'low', 'medium', 'high', 'xhigh', 'max']
    : loopback && profile.providerId === 'web_provider'
      ? ['low', 'medium', 'high', 'xhigh', 'max']
      : ['low', 'high', 'max'];
  if (!efforts.includes(input.effort)) throw new Error('formalization_relay_effort_invalid');
  if (input.timeoutMs !== undefined && (!Number.isSafeInteger(input.timeoutMs) || input.timeoutMs <= 0))
    throw new Error('formalization_relay_timeout_invalid');
  const idleMs = input.upstreamIdleTimeoutMs;
  if (idleMs !== undefined && (input.native || !Number.isSafeInteger(idleMs) || idleMs <= 0 || idleMs > 2_147_483_647))
    throw new Error('formalization_relay_idle_timeout_invalid');
  input.signal?.throwIfAborted();
  const socketPath = !loopback && input.socketPath ? path.resolve(input.socketPath) : undefined;
  if (!loopback) {
    if (!socketPath) throw new Error('formalization_relay_socket_invalid');
    assertMathCanonicalPath(socketPath);
    const parent = fs.statSync(path.dirname(socketPath));
    if (
      !parent.isDirectory() ||
      (parent.mode & 0o077) !== 0 ||
      (process.getuid && parent.uid !== process.getuid()) ||
      Buffer.byteLength(socketPath) > 100 ||
      fs.existsSync(socketPath)
    )
      throw new Error('formalization_relay_socket_invalid');
  }
  const apiKey = randomBytes(32).toString('hex'),
    expectedAuth = Buffer.from('Bearer ' + apiKey);
  const env = { ...(input.env ?? process.env) };
  const nativeCredential =
    profile.providerId === 'sub2api' && nativeProcess
      ? new nativeProcess.Sub2ApiCredential(
          profile.envKey ? env[profile.envKey] : undefined,
          profile.command
            ? {
                executable: profile.command.command,
                profile: input.profile,
                args: profile.command.args,
                environment: Object.fromEntries(
                  Object.entries(env).filter((entry): entry is [string, string] => entry[1] !== undefined),
                ),
                timeoutMs: profile.command.timeoutMs,
                refreshMs: profile.command.refreshMs,
              }
            : undefined,
        )
      : undefined;
  const active = new Set<AbortController>(),
    tasks = new Set<Promise<void>>();
  const authController = new AbortController();
  let cached: { key: string; expiresAt: number } | undefined, loading: Promise<string> | undefined;
  let closed = false,
    closing: Promise<void> | undefined,
    httpHost: string = HTTP_HOST;
  const loadCredential = async (): Promise<string> => {
    if (closed) throw new RelayError(503, 'relay_closed');
    if (cached && cached.expiresAt > Date.now()) return cached.key;
    if (loading) return loading;
    const attempt = (async () => {
      try {
        if (nativeCredential) return await nativeCredential.load();
        let key: string;
        if (profile.envKey) key = credential(env[profile.envKey]);
        else {
          const command = profile.command!;
          const result = await runMathProcess(command.command, command.args, {
            cwd: input.profile,
            env,
            signal: authController.signal,
            timeoutMs: command.timeoutMs,
            outputLimit: MAX_CREDENTIAL_BYTES,
            outputCapture: 'head',
            stopGraceMs: 0,
          });
          if (
            result.exitCode !== 0 ||
            result.timedOut ||
            result.aborted ||
            result.errorCode ||
            mathDigest(result.stdout) !== result.stdoutSha256
          )
            throw new Error();
          key = credential(result.stdout);
        }
        if (closed) throw new Error();
        cached = {
          key,
          expiresAt: profile.command ? Date.now() + profile.command.refreshMs : Number.POSITIVE_INFINITY,
        };
        return key;
      } catch {
        throw new RelayError(502, 'host_credential_unavailable');
      }
    })();
    loading = attempt;
    return attempt.finally(() => {
      if (loading === attempt) loading = undefined;
    });
  };
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    response.setHeader('X-Content-Type-Options', 'nosniff');
    const auth = Buffer.from(
      input.native?.authHeader === 'x-api-key'
        ? 'Bearer ' + (request.headers['x-api-key'] ?? '')
        : (request.headers.authorization ?? ''),
    );
    const sensitive = new Set([
      'host',
      'authorization',
      'x-api-key',
      'content-type',
      'content-length',
      'transfer-encoding',
    ]);
    const seen = new Set<string>();
    for (let i = 0; i < request.rawHeaders.length; i += 2) {
      const name = request.rawHeaders[i].toLowerCase();
      if (sensitive.has(name) && seen.has(name)) return errorResponse(response, 400, 'duplicate_request_header');
      seen.add(name);
    }
    if (
      request.headers.host !== httpHost ||
      request.headers.origin ||
      (request.headers['sec-fetch-site'] && request.headers['sec-fetch-site'] !== 'none')
    )
      return errorResponse(response, 403, 'invalid_relay_host');
    if (auth.length !== expectedAuth.length || !timingSafeEqual(auth, expectedAuth))
      return errorResponse(response, 401, 'invalid_relay_authorization');
    const route = input.native?.route ?? ROUTE;
    if (!(input.native?.routes ?? [route]).includes(request.url ?? ''))
      return errorResponse(response, 404, 'unknown_relay_route');
    if (request.method !== 'POST') return errorResponse(response, 405, 'unsupported_relay_method');
    if (closed || active.size >= MAX_ACTIVE_REQUESTS) return errorResponse(response, 429, 'relay_unavailable');
    const controller = new AbortController();
    active.add(controller);
    const abort = () => {
      if (!response.writableEnded) controller.abort();
    };
    let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
    let admission: ModelRequestAdmission | undefined, observer: ReturnType<typeof responseUsageObserver> | undefined;
    let upstreamAttempted = false,
      failure: ModelRequestMissingReason | undefined;
    const cancelRead = () => {
      if (!request.complete) request.destroy();
      void reader?.cancel().catch(() => {});
    };
    controller.signal.addEventListener('abort', cancelRead, { once: true });
    request.once('aborted', abort);
    response.once('close', abort);
    const timer = input.timeoutMs === undefined ? undefined : setTimeout(() => controller.abort(), input.timeoutMs);
    timer?.unref();
    let idleTimer: ReturnType<typeof setTimeout> | undefined;
    const renewIdleTimeout = () => {
      if (idleMs === undefined || controller.signal.aborted) return;
      if (idleTimer) {
        idleTimer.refresh();
        return;
      }
      idleTimer = setTimeout(() => controller.abort(upstreamIdleTimeout), idleMs);
      idleTimer.unref();
    };
    try {
      const requestBody = await readRequest(request, input.native?.maxRequestBytes);
      let body = requestBody.body;
      if (input.native) body = input.native.admit(body, request.url!);
      else if (nativeProcess) admitNativeResponsesJson(requestBody.json, input.model, input.effort, input.outputSchema);
      else admitResponsesRequest(body, input.model, input.effort, input.outputSchema);
      controller.signal.throwIfAborted();
      const key = await loadCredential();
      await input.requestGate?.beforeRequest?.(controller.signal);
      controller.signal.throwIfAborted();
      const nativeThread = nativeRequestThread(body, request);
      admission = input.requestGate?.({
        requestId: randomUUID(),
        source: input.native ? 'native-model-relay' : 'responses-relay',
        ...(nativeThread ? { threadId: nativeThread } : {}),
      });
      if (admission?.allowed === false) throw new RelayError(403, admission.reason);
      // Copy no caller URL components, cookies, proxy settings or headers beyond the protocol's validated list.
      // Bun's implicit fetch socket timeout must not impose a model deadline.
      const upstreamInit: RelayRequestInit = {
        method: 'POST',
        redirect: 'error',
        signal: controller.signal,
        timeout: false,
        headers: {
          ...forwardedHeaders(request, input.native?.forwardHeaders),
          ...((input.native?.upstreamAuthHeader ?? input.native?.authHeader) === 'x-api-key'
            ? { 'x-api-key': key }
            : { Authorization: 'Bearer ' + key }),
          ...input.native?.headers,
          'Content-Type': 'application/json',
          Accept: body.stream === true ? 'text/event-stream' : 'application/json',
        },
        body: JSON.stringify(body),
      };
      upstreamAttempted = true;
      renewIdleTimeout();
      const upstream = await fetchUpstream(
        input.native?.routeEndpoints?.[request.url!] ?? profile.endpoint,
        upstreamInit,
      );
      controller.signal.throwIfAborted();
      if (!upstream.ok) {
        failure = 'upstream-http-error';
        const status = upstream.status >= 400 && upstream.status <= 599 ? upstream.status : 502;
        if (
          input.native?.forwardUpstreamErrors &&
          (await forwardUpstreamError(upstream, response, status, key, controller.signal))
        )
          return;
        void upstream.body?.cancel().catch(() => {});
        throw new RelayError(status, 'upstream_request_failed');
      }
      const contentType = upstream.headers.get('content-type')?.split(';')[0].trim().toLowerCase();
      if (
        !upstream.body ||
        !['application/json', 'text/event-stream'].includes(contentType ?? '') ||
        (body.stream === true && contentType !== 'text/event-stream')
      ) {
        void upstream.body?.cancel().catch(() => {});
        throw new RelayError(502, 'unsupported_upstream_response');
      }
      response.writeHead(200, { 'Content-Type': contentType!, 'Cache-Control': 'no-store', Connection: 'close' });
      response.flushHeaders();
      const streaming = contentType === 'text/event-stream';
      observer = input.native ? input.native.observe(streaming) : responseUsageObserver(streaming, renewIdleTimeout);
      const filter = redactor(key);
      reader = upstream.body.getReader();
      while (true) {
        const chunk = await reader.read();
        controller.signal.throwIfAborted();
        if (!chunk.done) {
          if (!streaming && chunk.value.byteLength) renewIdleTimeout();
          observer.accept(chunk.value);
        }
        const forwarded = filter(chunk.done ? undefined : chunk.value);
        // A Responses terminal event ends generation even if the provider keeps its
        // HTTP stream open. Flush the redactor's tail so Codex sees that full event,
        // then settle its usage and cancel the completed transport in finally.
        if (!chunk.done && observer.terminal) forwarded.push(...filter(undefined));
        for (const data of forwarded) {
          if (response.destroyed || controller.signal.aborted) throw new Error();
          if (!response.write(data)) await once(response, 'drain', { signal: controller.signal });
        }
        if (chunk.done || observer.terminal) break;
      }
      response.end();
    } catch (cause) {
      const timedOut = controller.signal.reason === upstreamIdleTimeout;
      const cancelled = controller.signal.aborted && !timedOut;
      failure ??= cancelled ? 'request-cancelled' : 'upstream-transport-error';
      if (timedOut) errorResponse(response, upstreamIdleTimeout.status, upstreamIdleTimeout.code);
      else
        errorResponse(
          response,
          cancelled ? 499 : cause instanceof RelayError ? cause.status : 502,
          cancelled
            ? 'relay_request_cancelled'
            : cause instanceof RelayError
              ? cause.code
              : 'upstream_transport_failed',
        );
    } finally {
      try {
        if (upstreamAttempted) {
          const receipt = observer?.finish(failure) ?? {
            complete: false,
            outcome: failure === 'request-cancelled' ? ('cancelled' as const) : ('failed' as const),
            missingReason: failure ?? 'unknown',
          };
          if (admission?.allowed) admission.settle(receipt);
          if (!receipt.complete) input.onUsageIncomplete?.();
        }
      } finally {
        clearTimeout(timer);
        clearTimeout(idleTimer);
        controller.abort();
        await reader?.cancel().catch(() => {});
        controller.signal.removeEventListener('abort', cancelRead);
        active.delete(controller);
        request.off('aborted', abort);
        response.off('close', abort);
      }
    }
  };
  const server = createServer((request, response) => {
    const task = handle(request, response);
    tasks.add(task);
    void task.finally(() => tasks.delete(task)).catch(() => response.destroy());
  });
  // Protocol/header bounds do not cap model generation duration or total response bytes.
  server.requestTimeout = 30000;
  server.headersTimeout = 10000;
  server.maxHeadersCount = 64;
  server.maxConnections = 16;
  server.on('connect', (_request, socket) => socket.destroy());
  server.on('upgrade', (_request, socket) => socket.destroy());
  server.on('clientError', (_error, socket) => {
    socket.end('HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
  });
  await new Promise<void>((resolve, reject) => {
    const failed = () => {
      reject(new Error('formalization_relay_socket_unavailable'));
    };
    server.once('error', failed);
    const listening = () => {
      server.off('error', failed);
      resolve();
    };
    if (loopback) server.listen(0, '127.0.0.1', listening);
    else server.listen(socketPath!, listening);
  });
  if (loopback) httpHost = '127.0.0.1:' + (server.address() as AddressInfo).port;
  try {
    if (socketPath) fs.chmodSync(socketPath, 0o600);
  } catch {
    server.close();
    throw new Error('formalization_relay_socket_unavailable');
  }
  const stop = () => {
    void close();
  };
  const close = () =>
    (closing ??= (async () => {
      closed = true;
      cached = undefined;
      nativeCredential?.close();
      authController.abort();
      input.signal?.removeEventListener('abort', stop);
      for (const controller of active) controller.abort();
      const stopped = new Promise<void>(resolve => server.close(() => resolve()));
      server.closeAllConnections();
      await stopped;
      await Promise.allSettled([...tasks]);
    })());
  input.signal?.addEventListener('abort', stop, { once: true });
  if (input.signal?.aborted) {
    await close();
    throw new Error('formalization_relay_cancelled');
  }
  return {
    socketPath,
    ...(loopback ? { baseUrl: 'http://' + httpHost + '/v1' } : {}),
    apiKey,
    httpHost,
    route: input.native?.route ?? ROUTE,
    receipt: {
      schema: 'theoremos.formalization-relay.v1',
      providerId: profile.providerId,
      wireApi: input.native?.wireApi ?? 'responses',
      endpoint: profile.endpoint,
      model: input.model,
      effort: input.effort,
      transport: loopback ? 'loopback-http' : 'unix-http',
      httpHost,
      credentialLocation: 'host-only',
      credentialSource: profile.envKey ? 'environment' : 'auth-command',
    },
    close,
  };
}
