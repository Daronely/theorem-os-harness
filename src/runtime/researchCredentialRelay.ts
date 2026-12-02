import { isIP } from 'node:net';
import {
  RelayError,
  responseUsageObserver,
  startFormalizationRelay,
  type FormalizationRelay,
  type NativeRelayProtocol,
} from './formalizationRelay';
import type { CliConfiguration } from './cliConfiguration';
import { nativeUsageObserver } from './sealedRoleProtocol';

/* Research sessions keep their native tools and network, but the provider credential stays in
 * this host process. The sandboxed client receives a loopback relay URL and a disposable
 * capability that the relay accepts only for its fixed upstream endpoint. */

type WireApi = NativeRelayProtocol['wireApi'];
type Json = Record<string, unknown>;
const HOST_KEY = 'THEOREMOS_RESEARCH_HOST_KEY';
const object = (value: unknown): Json =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Json) : {};
const blockedHeader =
  /^(?:authorization|x-api-key|host|cookie|content-type|content-length|transfer-encoding|connection|proxy-.*)$/iu;

/** Claude Code credential variables; any of them is removed from the sandbox environment. */
export const CLAUDE_RESEARCH_CREDENTIALS = [
  'ANTHROPIC_API_KEY',
  'ANTHROPIC_AUTH_TOKEN',
  'CLAUDE_CODE_OAUTH_TOKEN',
] as const;
/** OpenCode's default credential variables, plus secret-like names its provider references. */
export const OPENCODE_RESEARCH_CREDENTIALS = ['OPENAI_API_KEY', 'ANTHROPIC_API_KEY', 'OPENCODE_API_KEY'] as const;
const secretName = /API[_-]?KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL|PRIVATE[_-]?KEY/iu;

export type ResearchCredentialRelay = Readonly<{
  /** Environment for the sandboxed native process: no host credential, only the relay capability. */
  environment: NodeJS.ProcessEnv;
  relay: FormalizationRelay;
  /** Fail before launch if any projected value would still carry the host credential. */
  assertNotProjected: (values: Iterable<unknown>) => void;
  close: () => Promise<void>;
}>;

/** HTTPS, or plain HTTP only to loopback/private hosts the sandbox could already reach. */
export function researchUpstreamBase(value: string): string {
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    throw new Error('math_research_provider_endpoint_invalid');
  }
  const host = url.hostname.replace(/^\[|\]$/gu, '');
  const [first, second] = host.split('.').map(Number);
  const local =
    host === 'localhost' ||
    host === '::1' ||
    host === 'host.docker.internal' ||
    (isIP(host) === 4 &&
      (first === 127 ||
        first === 10 ||
        (first === 172 && second >= 16 && second <= 31) ||
        (first === 192 && second === 168)));
  if (
    (url.protocol !== 'https:' && !(url.protocol === 'http:' && local)) ||
    url.username ||
    url.password ||
    url.search ||
    url.hash
  )
    throw new Error('math_research_provider_endpoint_invalid');
  return url.href.replace(/\/+$/u, '');
}

/** Credential custody only: research keeps native request shapes, models and tools. */
export function researchRelayProtocol(input: {
  wireApi: WireApi;
  routes: Readonly<Record<string, string>>;
  upstreamAuthHeader: 'authorization' | 'x-api-key';
  headers?: Readonly<Record<string, string>>;
}): NativeRelayProtocol {
  const routes = Object.keys(input.routes);
  if (!routes.length) throw new Error('math_research_relay_routes_invalid');
  for (const name of Object.keys(input.headers ?? {}))
    if (blockedHeader.test(name)) throw new Error('math_research_provider_header_unsupported');
  return {
    endpoint: input.routes[routes[0]],
    envKey: HOST_KEY,
    wireApi: input.wireApi,
    route: routes[0],
    routes,
    routeEndpoints: input.routes,
    upstreamAuthHeader: input.upstreamAuthHeader,
    forwardUpstreamErrors: true,
    maxRequestBytes: 32 * 1024 * 1024, // Anthropic's documented Messages request limit.
    ...(input.wireApi === 'anthropic-messages'
      ? { authHeader: 'x-api-key' as const, forwardHeaders: ['anthropic-version', 'anthropic-beta'] }
      : {}),
    ...(input.headers && Object.keys(input.headers).length ? { headers: input.headers } : {}),
    admit(body) {
      if (typeof body.model !== 'string' || !body.model) throw new RelayError(400, 'invalid_model_request');
      return body;
    },
    observe: streaming =>
      input.wireApi === 'responses' ? responseUsageObserver(streaming) : nativeUsageObserver(input.wireApi, streaming),
  };
}

async function startRelay(protocol: NativeRelayProtocol, credential: string, model: string, signal?: AbortSignal) {
  // Effort is not admitted here; research clients choose native request parameters.
  return startFormalizationRelay({
    transport: 'loopback-http',
    profile: '',
    model,
    effort: 'none',
    env: { [HOST_KEY]: credential },
    signal,
    native: protocol,
  });
}

function custody(
  relay: FormalizationRelay,
  credential: string,
  environment: NodeJS.ProcessEnv,
): ResearchCredentialRelay {
  const assertNotProjected = (values: Iterable<unknown>) => {
    for (const value of values)
      if (typeof value === 'string' && value.includes(credential))
        throw new Error('math_research_credential_projection_forbidden');
  };
  return { environment, relay, assertNotProjected, close: relay.close };
}

/** Claude Code calls `${ANTHROPIC_BASE_URL}/v1/messages`; only the relay sees the key or bearer token.
 * Without a host credential there is nothing to hold back and the launch is unchanged. */
export async function prepareClaudeResearchRelay(
  environment: NodeJS.ProcessEnv,
  model: string,
  signal?: AbortSignal,
): Promise<ResearchCredentialRelay | undefined> {
  const envKey = environment.ANTHROPIC_API_KEY
    ? 'ANTHROPIC_API_KEY'
    : environment.ANTHROPIC_AUTH_TOKEN
      ? 'ANTHROPIC_AUTH_TOKEN'
      : undefined;
  if (!envKey) {
    // Subscription OAuth needs Claude-specific upstream handling; never project it instead.
    if (environment.CLAUDE_CODE_OAUTH_TOKEN) throw new Error('math_claude_oauth_credential_relay_unsupported');
    return;
  }
  const credential = environment[envKey]!;
  const base = researchUpstreamBase(environment.ANTHROPIC_BASE_URL || 'https://api.anthropic.com');
  const routes: Record<string, string> = {};
  for (const route of ['/v1/messages', '/v1/messages/count_tokens'])
    for (const query of ['', '?beta=true']) routes[route + query] = base + route;
  const relay = await startRelay(
    researchRelayProtocol({
      wireApi: 'anthropic-messages',
      routes,
      upstreamAuthHeader: envKey === 'ANTHROPIC_AUTH_TOKEN' ? 'authorization' : 'x-api-key',
    }),
    credential,
    model,
    signal,
  );
  const sandbox: NodeJS.ProcessEnv = { ...environment };
  for (const name of [...CLAUDE_RESEARCH_CREDENTIALS, 'ANTHROPIC_BASE_URL']) delete sandbox[name];
  for (const [name, value] of Object.entries(sandbox)) if (value?.includes(credential)) delete sandbox[name];
  sandbox.ANTHROPIC_API_KEY = relay.apiKey;
  sandbox.ANTHROPIC_BASE_URL = 'http://' + relay.httpHost;
  const selected = custody(relay, credential, sandbox);
  try {
    selected.assertNotProjected(Object.values(sandbox));
  } catch (error) {
    await relay.close();
    throw error;
  }
  return selected;
}

/** OpenCode expands `{env:NAME}` inside provider strings; `{file:}` is rejected when the profile is bound. */
function expand(value: unknown, env: NodeJS.ProcessEnv): string | undefined {
  if (typeof value !== 'string') return;
  if (value.includes('{file:')) throw new Error('math_opencode_file_configuration_unsupported');
  return value.replace(/\{env:([A-Za-z_][A-Za-z0-9_]*)\}/gu, (_match, name: string) => env[name] ?? '') || undefined;
}

/** Rewrite one OpenCode provider so its only credential is a relay capability.
 * Credential variables are always removed from the sandbox environment. */
export async function prepareOpenCodeResearchRelay(input: {
  providerID: string;
  provider: Json;
  model: string;
  environment: NodeJS.ProcessEnv;
  signal?: AbortSignal;
}): Promise<{ provider: Json; environment: NodeJS.ProcessEnv; relay?: ResearchCredentialRelay }> {
  const { providerID, provider } = input,
    env = input.environment,
    options = object(provider.options);
  const declared = Array.isArray(provider.env)
    ? provider.env.filter((name): name is string => typeof name === 'string')
    : [];
  const referenced = [...JSON.stringify(provider).matchAll(/\{env:([A-Za-z_][A-Za-z0-9_]*)\}/gu)].map(
    match => match[1],
  );
  const keyNames =
    typeof options.apiKey === 'string'
      ? [...options.apiKey.matchAll(/\{env:([A-Za-z_][A-Za-z0-9_]*)\}/gu)].map(match => match[1])
      : [];
  const credentialNames = new Set<string>([
    ...OPENCODE_RESEARCH_CREDENTIALS,
    ...declared,
    ...keyNames,
    ...referenced.filter(name => secretName.test(name)),
  ]);
  const sandbox: NodeJS.ProcessEnv = { ...env };
  for (const name of credentialNames) delete sandbox[name];
  const npm =
    typeof provider.npm === 'string'
      ? provider.npm
      : providerID === 'anthropic'
        ? '@ai-sdk/anthropic'
        : providerID === 'openai'
          ? '@ai-sdk/openai'
          : undefined;
  const wireApi: WireApi | undefined =
    npm === '@ai-sdk/anthropic'
      ? 'anthropic-messages'
      : npm === '@ai-sdk/openai'
        ? 'responses'
        : npm === '@ai-sdk/openai-compatible'
          ? 'chat-completions'
          : undefined;
  const declaredKey = declared.map(name => env[name]).find(Boolean);
  const defaultKey =
    wireApi === 'anthropic-messages' ? env.ANTHROPIC_API_KEY : wireApi === 'responses' ? env.OPENAI_API_KEY : undefined;
  const credential = wireApi ? (expand(options.apiKey, env) ?? declaredKey ?? defaultKey) : undefined;
  if (!credential) {
    // A host credential this adapter cannot relay must not fall back to sandbox projection.
    if (
      (options.apiKey !== undefined && expand(options.apiKey, env)) ||
      [...credentialNames].some(name => env[name] && !wireApi)
    )
      throw new Error('math_opencode_provider_relay_unsupported');
    return { provider, environment: sandbox };
  }
  const configuredBase =
    expand(options.baseURL, env) ??
    (wireApi === 'anthropic-messages'
      ? env.ANTHROPIC_BASE_URL
      : wireApi === 'responses'
        ? env.OPENAI_BASE_URL
        : undefined) ??
    (wireApi === 'anthropic-messages'
      ? 'https://api.anthropic.com/v1'
      : wireApi === 'responses'
        ? 'https://api.openai.com/v1'
        : undefined);
  if (!configuredBase) throw new Error('math_opencode_provider_endpoint_unavailable');
  // Aliases of the key under any other name are credentials too.
  for (const [name, value] of Object.entries(sandbox)) if (value?.includes(credential)) delete sandbox[name];
  const base = researchUpstreamBase(configuredBase);
  const suffix =
    wireApi === 'anthropic-messages' ? '/messages' : wireApi === 'responses' ? '/responses' : '/chat/completions';
  const headers = Object.fromEntries(
    Object.entries(object(options.headers)).map(([name, value]) => {
      const resolved = expand(value, env);
      if (
        resolved === undefined ||
        resolved.length > 4096 ||
        !/^[\x20-\x7e]*$/u.test(resolved) ||
        !/^[A-Za-z0-9-]{1,64}$/u.test(name)
      )
        throw new Error('math_research_provider_header_unsupported');
      return [name.toLowerCase(), resolved];
    }),
  );
  const relay = await startRelay(
    researchRelayProtocol({
      wireApi: wireApi!,
      routes: { ['/v1' + suffix]: base + suffix },
      upstreamAuthHeader: wireApi === 'anthropic-messages' ? 'x-api-key' : 'authorization',
      headers,
    }),
    credential,
    input.model,
    input.signal,
  );
  const { apiKey: _apiKey, baseURL: _baseURL, headers: _headers, ...remaining } = options;
  return {
    environment: sandbox,
    relay: custody(relay, credential, sandbox),
    provider: { ...provider, npm, options: { ...remaining, baseURL: relay.baseUrl, apiKey: relay.apiKey } },
  };
}

/** Paths a native client appends to its configured base, per wire API. Anthropic clients differ on
 * whether that base already ends in `/v1`, so both relative forms are accepted. */
const cliRelativeRoutes: Record<WireApi, readonly string[]> = {
  responses: ['/responses'],
  'chat-completions': ['/chat/completions'],
  'anthropic-messages': ['/messages', '/messages/count_tokens', '/v1/messages', '/v1/messages/count_tokens'].flatMap(
    route => [route, route + '?beta=true'],
  ),
};
const cliDefaultBase: Record<WireApi, string> = {
  responses: 'https://api.openai.com/v1',
  'chat-completions': 'https://api.openai.com/v1',
  'anthropic-messages': 'https://api.anthropic.com',
};

/** Generic CLI research launch. Inherited credentials never enter the sandbox: the declared
 * `researchProvider` key is held by a host relay and the client base points at that relay, which
 * forwards the client's base-relative path unchanged. Any other inherited credential, or one without
 * a declared wire API, fails closed instead of being projected. */
export async function prepareCliResearchRelay(input: {
  configuration: Pick<CliConfiguration, 'inheritEnvironment' | 'researchProvider' | 'sealedRole'>;
  environment: NodeJS.ProcessEnv;
  model: string;
  signal?: AbortSignal;
}): Promise<{ environment: NodeJS.ProcessEnv; relay?: ResearchCredentialRelay }> {
  const { configuration } = input,
    env = input.environment,
    binding = configuration.researchProvider;
  const inherited = configuration.inheritEnvironment.filter(name => secretName.test(name));
  const credentialNames = new Set([
    ...inherited,
    ...(binding ? [binding.apiKeyEnvironment] : []),
    // The sealed-role host key is loaded for formalization only; research never receives it.
    ...(configuration.sealedRole ? [configuration.sealedRole.provider.apiKeyEnvironment] : []),
  ]);
  const sandbox: NodeJS.ProcessEnv = { ...env };
  for (const name of credentialNames) delete sandbox[name];
  if (
    [...credentialNames].some(
      name => env[name] && name !== binding?.apiKeyEnvironment && configuration.inheritEnvironment.includes(name),
    )
  )
    throw new Error('math_cli_provider_relay_unsupported');
  const credential = binding && env[binding.apiKeyEnvironment];
  if (!binding || !credential) return { environment: sandbox };
  for (const [name, value] of Object.entries(sandbox)) if (value?.includes(credential)) delete sandbox[name];
  const base = researchUpstreamBase(env[binding.baseUrlEnvironment] || cliDefaultBase[binding.wireApi]);
  const routes = Object.fromEntries(
    cliRelativeRoutes[binding.wireApi].map(route => ['/v1' + route, base + route.replace(/\?.*$/u, '')]),
  );
  const relay = await startRelay(
    researchRelayProtocol({
      wireApi: binding.wireApi,
      routes,
      upstreamAuthHeader: binding.wireApi === 'anthropic-messages' ? 'x-api-key' : 'authorization',
    }),
    credential,
    input.model,
    input.signal,
  );
  sandbox[binding.apiKeyEnvironment] = relay.apiKey;
  sandbox[binding.baseUrlEnvironment] = 'http://' + relay.httpHost + '/v1';
  const selected = custody(relay, credential, sandbox);
  try {
    selected.assertNotProjected(Object.values(sandbox));
  } catch (error) {
    await relay.close();
    throw error;
  }
  return { environment: sandbox, relay: selected };
}
