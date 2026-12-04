import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

/** An ELF app-server fixture so the installed CLI exercises its real namespace and stdio transport. */
export function nativeRoleFixture(directory: string, answer: string, solver?: string) {
  fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
  const executable = path.join(directory, 'codex');
  const profile = path.join(directory, 'profile');
  fs.mkdirSync(profile, { mode: 0o700 });
  fs.writeFileSync(
    path.join(profile, 'config.toml'),
    `model = "deepseek-flash"
model_provider = "sub2api"
[model_providers.sub2api]
name = "Local fixture"
base_url = "http://127.0.0.1:8080/v1"
wire_api = "responses"
env_key = "SUB2API_WESTLAKE_API_KEY"
`,
  );
  const peer = `
import json, os, pathlib, sys, tomllib, urllib.error, urllib.request, uuid
${
  solver
    ? `if 'FORMALIZATION_RELAY_CAPABILITY' not in os.environ:
    exec(${JSON.stringify(solver)})
    sys.exit(0)
`
    : ''
}
${answer}

def send(**frame):
    print(json.dumps(frame), flush=True)

assert 'SUB2API_WESTLAKE_API_KEY' not in os.environ
assert 'THEOREMOS_PROVIDER_API_KEY' not in os.environ
with open('/profile/config.toml', 'rb') as f:
    isolated_profile = tomllib.load(f)
def rejected(headers, status):
    request = urllib.request.Request('http://127.0.0.1:18888/v1/responses', data=b'{}', headers=headers)
    try:
        urllib.request.urlopen(request, timeout=5)
        raise AssertionError('Unexpected relay response')
    except urllib.error.HTTPError as error:
        assert error.code == status, error
thread, total = str(uuid.uuid4()), 0
for line in sys.stdin:
    msg = json.loads(line)
    method, params = msg.get('method'), msg.get('params', {})
    def reply(result):
        send(id=msg['id'], result=result)
    if method == 'initialize':
        reply({})
    elif method == 'thread/start':
        provider = isolated_profile['model_provider']
        assert params['cwd'] == '/workspace' and params['modelProvider'] == provider
        reply(dict(thread={'id':thread}, model=params['model'], modelProvider=provider,
            reasoningEffort=params['config']['model_reasoning_effort'], approvalPolicy=params['approvalPolicy']))
    elif method == 'turn/start':
        assert params['cwd'] == '/workspace' and params['threadId'] == thread
        assert params['sandboxPolicy']['type'] == 'dangerFullAccess'
        rejected({'Content-Type': 'application/json'}, 401)
        rejected({'Content-Type': 'application/json',
            'Authorization': 'Bearer ' + os.environ['FORMALIZATION_RELAY_CAPABILITY']}, 400)
        turn, total = str(uuid.uuid4()), total + 4
        data = json.loads(pathlib.Path('INPUT.json').read_text())
        result = answer(data, params)
        reply({'turn':{'id':turn,'status':'inProgress'}})
        send(method='thread/tokenUsage/updated',params=dict(threadId=thread,turnId=turn,
            tokenUsage={'total':dict(inputTokens=total*3//4,cachedInputTokens=0,
                outputTokens=total//4,reasoningOutputTokens=0,totalTokens=total)}))
        item = dict(type='agentMessage',text=json.dumps(result) if result is not None else 'Fixture submitted.')
        send(method='item/completed',params=dict(threadId=thread,turnId=turn,item=item))
        send(method='turn/completed',params=dict(threadId=thread,turn=dict(id=turn,status='completed',items=[item])))
`;
  const bytes = [...Buffer.from(peer), 0].join(',');
  const compiled = spawnSync('cc', ['-x', 'c', '-', '-o', executable], {
    input: `#include <unistd.h>
static char peer[] = {${bytes}};
int main(void) {
  char *const argv[] = {"/usr/bin/python3", "-I", "-c", peer, 0};
  execv(argv[0], argv);
  return 1;
}`,
    encoding: 'utf8',
  });
  assert.equal(compiled.status, 0, compiled.stderr || String(compiled.error));
  return { executable, profile };
}
