import http from 'node:http';
import { once } from 'node:events';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import {
  prepareClaudeResearchRelay,
  prepareCliResearchRelay,
  prepareOpenCodeResearchRelay,
  researchUpstreamBase,
  type ResearchCredentialRelay,
} from '../src/runtime/researchCredentialRelay';

const MARKER = 'sk-host-research-marker-5521';
type Seen = { url?: string; headers: http.IncomingHttpHeaders; body: string };

describe('research credential relay', () => {
  let server: http.Server,
    upstream: string,
    seen: Seen[],
    reply: (request: Seen, response: http.ServerResponse) => void;
  const relays: ResearchCredentialRelay[] = [];
  beforeEach(async () => {
    seen = [];
    reply = (_request, response) => {
      response.setHeader('content-type', 'application/json');
      response.end(JSON.stringify({ id: 'msg_fixture', usage: { input_tokens: 3, output_tokens: 1 } }));
    };
    server = http.createServer((request, response) => {
      let body = '';
      request.setEncoding('utf8');
      request.on('data', chunk => {
        body += chunk;
      });
      request.on('end', () => {
        const entry = { url: request.url, headers: request.headers, body };
        seen.push(entry);
        reply(entry, response);
      });
    });
    server.listen(0, '127.0.0.1');
    await once(server, 'listening');
    upstream = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
  });
  afterEach(async () => {
    await Promise.all(relays.splice(0).map(relay => relay.close()));
    await new Promise<void>(resolve => server.close(() => resolve()));
  });
  const keep = <T extends ResearchCredentialRelay | undefined>(relay: T) => {
    if (relay) relays.push(relay);
    return relay;
  };
  const post = (url: string, headers: Record<string, string>, body: unknown = { model: 'any-model', max_tokens: 1 }) =>
    fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json', ...headers },
      body: JSON.stringify(body),
    });

  it('accepts HTTPS and private HTTP provider bases only', () => {
    expect(researchUpstreamBase('https://api.anthropic.com/')).toBe('https://api.anthropic.com');
    expect(researchUpstreamBase('http://127.0.0.1:8080/v1/')).toBe('http://127.0.0.1:8080/v1');
    expect(researchUpstreamBase('http://10.2.3.4/v1')).toBe('http://10.2.3.4/v1');
    for (const value of [
      'http://example.com/v1',
      'https://user:pass@api.example.com',
      'https://api.example.com/v1?key=x',
      'https://api.example.com/#x',
      'ftp://127.0.0.1',
      'not a url',
    ])
      expect(() => researchUpstreamBase(value)).toThrow('math_research_provider_endpoint_invalid');
  });

  it('keeps the Claude API key on the host and forwards native routes with the real key', async () => {
    const relay = keep(
      await prepareClaudeResearchRelay(
        {
          PATH: '/bin',
          ANTHROPIC_API_KEY: MARKER,
          ANTHROPIC_AUTH_TOKEN: 'secondary-token',
          CLAUDE_CODE_OAUTH_TOKEN: 'oauth-token',
          ANTHROPIC_BASE_URL: upstream,
          COPIED_KEY: 'prefix-' + MARKER,
        },
        'claude-fixture',
      ),
    )!;
    const env = relay.environment;
    expect(JSON.stringify(env)).not.toMatch(/sk-host-research|secondary-token|oauth-token/u);
    expect(env.CLAUDE_CODE_OAUTH_TOKEN).toBeUndefined();
    expect(env.ANTHROPIC_AUTH_TOKEN).toBeUndefined();
    expect(env.ANTHROPIC_API_KEY).toBe(relay.relay.apiKey);
    expect(env.ANTHROPIC_BASE_URL).toBe('http://' + relay.relay.httpHost);
    expect(env.PATH).toBe('/bin');
    const capability = {
      'x-api-key': env.ANTHROPIC_API_KEY!,
      'anthropic-version': '2023-06-01',
      'anthropic-beta': 'fixture-beta',
      'x-sandbox-header': 'dropped',
    };
    const message = await post(env.ANTHROPIC_BASE_URL + '/v1/messages?beta=true', capability);
    expect(message.status).toBe(200);
    expect(await message.json()).toMatchObject({ id: 'msg_fixture' });
    expect((await post(env.ANTHROPIC_BASE_URL + '/v1/messages/count_tokens', capability)).status).toBe(200);
    expect(seen.map(request => request.url)).toEqual(['/v1/messages', '/v1/messages/count_tokens']);
    expect(seen[0].headers['x-api-key']).toBe(MARKER);
    expect(seen[0].headers.authorization).toBeUndefined();
    expect(seen[0].headers['anthropic-beta']).toBe('fixture-beta');
    expect(seen[0].headers['anthropic-version']).toBe('2023-06-01');
    expect(seen[0].headers['x-sandbox-header']).toBeUndefined();
    expect(JSON.parse(seen[0].body).model).toBe('any-model');
    expect((await post(env.ANTHROPIC_BASE_URL + '/v1/messages', { 'x-api-key': 'wrong' })).status).toBe(401);
    expect((await post(env.ANTHROPIC_BASE_URL + '/v1/models', capability)).status).toBe(404);
    expect(seen).toHaveLength(2);
  });

  it('uses bearer upstream auth for ANTHROPIC_AUTH_TOKEN and forwards redacted provider errors', async () => {
    const relay = keep(
      await prepareClaudeResearchRelay({ ANTHROPIC_AUTH_TOKEN: MARKER, ANTHROPIC_BASE_URL: upstream }, 'm'),
    )!;
    reply = (_request, response) => {
      response.writeHead(429, {
        'content-type': 'application/json',
        'retry-after': '7',
        'x-provider-private': 'kept-out',
      });
      response.end(
        JSON.stringify({ type: 'error', error: { type: 'rate_limit_error', message: `limit for key ${MARKER}` } }),
      );
    };
    const failed = await post(relay.environment.ANTHROPIC_BASE_URL + '/v1/messages', {
      'x-api-key': relay.relay.apiKey,
    });
    expect(seen[0].headers.authorization).toBe('Bearer ' + MARKER);
    expect(seen[0].headers['x-api-key']).toBeUndefined();
    expect(failed.status).toBe(429);
    expect(failed.headers.get('retry-after')).toBe('7');
    expect(failed.headers.get('x-provider-private')).toBeNull();
    const text = await failed.text();
    expect(text).not.toContain(MARKER);
    expect(JSON.parse(text).error.type).toBe('rate_limit_error');
    reply = (_request, response) => {
      response.writeHead(500, { 'content-type': 'text/html' });
      response.end(`<p>${MARKER}</p>`);
    };
    const opaque = await post(relay.environment.ANTHROPIC_BASE_URL + '/v1/messages', {
      'x-api-key': relay.relay.apiKey,
    });
    expect(opaque.status).toBe(500);
    expect(await opaque.text()).not.toContain(MARKER);
  });

  it('launches unchanged without a credential and refuses to project subscription OAuth', async () => {
    expect(await prepareClaudeResearchRelay({ PATH: '/bin' }, 'm')).toBeUndefined();
    await expect(prepareClaudeResearchRelay({ CLAUDE_CODE_OAUTH_TOKEN: MARKER }, 'm')).rejects.toThrow(
      'math_claude_oauth_credential_relay_unsupported',
    );
    await expect(
      prepareClaudeResearchRelay({ ANTHROPIC_API_KEY: MARKER, ANTHROPIC_BASE_URL: 'http://example.com' }, 'm'),
    ).rejects.toThrow('math_research_provider_endpoint_invalid');
  });

  it('rewrites an OpenCode provider to the relay and strips every credential variable', async () => {
    const provider = {
      npm: '@ai-sdk/openai-compatible',
      models: { model: { name: 'Fixture' } },
      options: {
        baseURL: upstream + '/v1',
        apiKey: '{env:FIXTURE_PROVIDER_KEY}',
        headers: { 'X-Tenant': '{env:FIXTURE_TENANT}' },
        timeout: 9,
      },
    };
    const prepared = await prepareOpenCodeResearchRelay({
      providerID: 'fixture',
      provider,
      model: 'fixture/model',
      environment: {
        PATH: '/bin',
        FIXTURE_PROVIDER_KEY: MARKER,
        FIXTURE_TENANT: 'tenant-1',
        OPENAI_API_KEY: 'unused-openai',
        ANTHROPIC_API_KEY: 'unused-anthropic',
      },
    });
    keep(prepared.relay);
    expect(prepared.environment).toEqual({ PATH: '/bin', FIXTURE_TENANT: 'tenant-1' });
    const options = prepared.provider.options as Record<string, unknown>;
    expect(options).toEqual({
      timeout: 9,
      baseURL: prepared.relay!.relay.baseUrl,
      apiKey: prepared.relay!.relay.apiKey,
    });
    expect(JSON.stringify(prepared.provider)).not.toContain(MARKER);
    expect(() => prepared.relay!.assertNotProjected([`x${MARKER}`])).toThrow(
      'math_research_credential_projection_forbidden',
    );
    const response = await post(options.baseURL + '/chat/completions', { authorization: 'Bearer ' + options.apiKey });
    expect(response.status).toBe(200);
    expect(seen[0].url).toBe('/v1/chat/completions');
    expect(seen[0].headers.authorization).toBe('Bearer ' + MARKER);
    expect(seen[0].headers['x-tenant']).toBe('tenant-1');
  });

  it('fills the npm package and default key for built-in OpenCode providers', async () => {
    const prepared = await prepareOpenCodeResearchRelay({
      providerID: 'anthropic',
      provider: { models: {} },
      model: 'anthropic/m',
      environment: { ANTHROPIC_API_KEY: MARKER, ANTHROPIC_BASE_URL: upstream + '/v1' },
    });
    keep(prepared.relay);
    expect(prepared.provider.npm).toBe('@ai-sdk/anthropic');
    expect(prepared.environment).toEqual({ ANTHROPIC_BASE_URL: upstream + '/v1' });
    const options = prepared.provider.options as Record<string, string>;
    expect(
      (await post(options.baseURL + '/messages', { 'x-api-key': options.apiKey, 'anthropic-version': '2023-06-01' }))
        .status,
    ).toBe(200);
    expect(seen[0].url).toBe('/v1/messages');
    expect(seen[0].headers['x-api-key']).toBe(MARKER);
    const openai = await prepareOpenCodeResearchRelay({
      providerID: 'openai',
      provider: {},
      model: 'openai/m',
      environment: { OPENAI_API_KEY: MARKER, OPENAI_BASE_URL: upstream + '/v1' },
    });
    keep(openai.relay);
    const openaiOptions = openai.provider.options as Record<string, string>;
    expect(
      (await post(openaiOptions.baseURL + '/responses', { authorization: 'Bearer ' + openaiOptions.apiKey })).status,
    ).toBe(200);
    expect(seen[1].url).toBe('/v1/responses');
    expect(seen[1].headers.authorization).toBe('Bearer ' + MARKER);
  });

  it('keeps keyless providers unchanged and fails closed for providers it cannot relay', async () => {
    const keyless = { npm: '@ai-sdk/openai-compatible', options: { baseURL: upstream + '/v1' } };
    const prepared = await prepareOpenCodeResearchRelay({
      providerID: 'local',
      provider: keyless,
      model: 'local/m',
      environment: { PATH: '/bin', OPENAI_API_KEY: 'unused' },
    });
    expect(prepared).toEqual({ provider: keyless, environment: { PATH: '/bin' } });
    await expect(
      prepareOpenCodeResearchRelay({
        providerID: 'google',
        provider: { npm: '@ai-sdk/google', env: ['GOOGLE_API_KEY'] },
        model: 'google/m',
        environment: { GOOGLE_API_KEY: MARKER },
      }),
    ).rejects.toThrow('math_opencode_provider_relay_unsupported');
    await expect(
      prepareOpenCodeResearchRelay({
        providerID: 'other',
        provider: { npm: 'custom-sdk', options: { apiKey: MARKER } },
        model: 'other/m',
        environment: {},
      }),
    ).rejects.toThrow('math_opencode_provider_relay_unsupported');
    await expect(
      prepareOpenCodeResearchRelay({
        providerID: 'compat',
        provider: { npm: '@ai-sdk/openai-compatible', options: { apiKey: '{env:COMPAT_KEY}' } },
        model: 'compat/m',
        environment: { COMPAT_KEY: MARKER },
      }),
    ).rejects.toThrow('math_opencode_provider_endpoint_unavailable');
  });

  it('relays a declared CLI provider and forwards the client path relative to its base', async () => {
    const configuration = {
      inheritEnvironment: ['FIXTURE_KEY', 'FIXTURE_BASE'],
      sealedRole: {
        provider: {
          wireApi: 'responses' as const,
          baseUrl: 'https://sealed.example.test/v1',
          apiKeyEnvironment: 'SEALED_HOST_KEY',
        },
        client: { baseUrlEnvironment: 'A', apiKeyEnvironment: 'B' },
        profileFiles: {},
      },
      researchProvider: {
        wireApi: 'anthropic-messages' as const,
        apiKeyEnvironment: 'FIXTURE_KEY',
        baseUrlEnvironment: 'FIXTURE_BASE',
      },
    };
    const prepared = await prepareCliResearchRelay({
      configuration,
      model: 'm',
      environment: {
        PATH: '/bin',
        FIXTURE_KEY: MARKER,
        FIXTURE_BASE: upstream,
        SEALED_HOST_KEY: 'sealed-only',
        ALIAS: MARKER,
      },
    });
    const relay = keep(prepared.relay)!,
      env = prepared.environment;
    expect(env).toEqual({
      PATH: '/bin',
      FIXTURE_KEY: relay.relay.apiKey,
      FIXTURE_BASE: 'http://' + relay.relay.httpHost + '/v1',
    });
    const headers = { 'x-api-key': env.FIXTURE_KEY!, 'anthropic-version': '2023-06-01' };
    // A root-style Anthropic base appends /v1/messages; a /v1-style base appends /messages.
    expect((await post(env.FIXTURE_BASE + '/v1/messages?beta=true', headers)).status).toBe(200);
    expect((await post(env.FIXTURE_BASE + '/messages/count_tokens', headers)).status).toBe(200);
    expect((await post(env.FIXTURE_BASE + '/chat/completions', headers)).status).toBe(404);
    expect(seen.map(request => [request.url, request.headers['x-api-key']])).toEqual([
      ['/v1/messages', MARKER],
      ['/messages/count_tokens', MARKER],
    ]);
  });

  it('strips CLI credentials it does not relay and refuses inherited ones', async () => {
    const binding = {
      wireApi: 'chat-completions' as const,
      apiKeyEnvironment: 'OPENAI_API_KEY',
      baseUrlEnvironment: 'OPENAI_BASE_URL',
    };
    expect(
      await prepareCliResearchRelay({
        configuration: { inheritEnvironment: ['OPENAI_API_KEY', 'OPENAI_BASE_URL'], researchProvider: binding },
        model: 'm',
        environment: { PATH: '/bin', OPENAI_BASE_URL: upstream },
      }),
    ).toEqual({ environment: { PATH: '/bin', OPENAI_BASE_URL: upstream } });
    expect(
      await prepareCliResearchRelay({
        configuration: { inheritEnvironment: ['RESEARCH_ENDPOINT'] },
        model: 'm',
        environment: { RESEARCH_ENDPOINT: upstream },
      }),
    ).toEqual({ environment: { RESEARCH_ENDPOINT: upstream } });
    for (const configuration of [
      { inheritEnvironment: ['GEMINI_API_KEY'] },
      { inheritEnvironment: ['OPENAI_API_KEY', 'OPENAI_BASE_URL', 'HF_TOKEN'], researchProvider: binding },
    ])
      await expect(
        prepareCliResearchRelay({
          configuration,
          model: 'm',
          environment: { GEMINI_API_KEY: MARKER, OPENAI_API_KEY: MARKER, HF_TOKEN: 'hf' },
        }),
      ).rejects.toThrow('math_cli_provider_relay_unsupported');
    await expect(
      prepareCliResearchRelay({
        configuration: { inheritEnvironment: ['OPENAI_API_KEY', 'OPENAI_BASE_URL'], researchProvider: binding },
        model: 'm',
        environment: { OPENAI_API_KEY: MARKER, OPENAI_BASE_URL: 'http://example.com/v1' },
      }),
    ).rejects.toThrow('math_research_provider_endpoint_invalid');
  });
});
