#!/usr/bin/python3
import json, os, re, shutil, subprocess, sys
import shlex
import tomllib, urllib.request
if os.environ.get('FIXTURE_LIBRARY_REQUEST'):
    import runpy
    from pathlib import Path
    request_library = runpy.run_path(str(Path(__file__).with_name('native-library-request.py')))['request_library']
if os.environ.get('FIXTURE_LOG'): sys.stderr=open(os.environ['FIXTURE_LOG'],'w', buffering=1)
def send(**frame): print(json.dumps(frame), flush=True)
for line in sys.stdin:
    msg = json.loads(line)
    method, params = msg.get('method'), msg.get('params', {})
    def reply(result): send(id=msg['id'], result=result)
    if method == 'initialize':
        assert shutil.which('bun') is None
        reply({})
    elif method in ['thread/start', 'thread/resume']:
        if method=='thread/resume': assert params['threadId']=='offline-fixture-thread'
        guide = params['developerInstructions']
        match = re.search(r"'([^']+/math\.native)' check-lean",guide)
        assert match and 'bun ' not in guide
        tool = match.group(1)
        assert os.access(tool,os.X_OK)
        assert params['config']['permissions.math-worker.filesystem'][params['cwd']] == 'write'
        assert params['config']['allow_login_shell'] is False
        reply(dict(thread={'id':'offline-fixture-thread'},model=params['model'],modelProvider=params['config']['model_provider'],
            reasoningEffort=params['config']['model_reasoning_effort'],approvalPolicy=params['approvalPolicy'],
            activePermissionProfile={'id':params['config']['default_permissions']}))
    elif method == 'turn/interrupt': reply({})
    elif method in ['fs/watch', 'fs/unwatch']: reply({'path':params.get('path','/')})
    elif method == 'turn/start':
        assert params['approvalPolicy'] == 'never' and 'sandboxPolicy' not in params
        assert params['input'][0]['type'] == 'text' and 'Original problem:' in params['input'][0]['text']
        if rule := os.environ.get('FIXTURE_MODULE_RULE'):
            assert rule in guide or rule in params['input'][0]['text']
        if os.environ.get('FIXTURE_HTTPS_MODEL') or os.environ.get('FIXTURE_LIBRARY_REQUEST'):
            assert 'THEOREMOS_PROVIDER_API_KEY' not in os.environ
            profile = os.path.join(os.environ['CODEX_HOME'], 'config.toml')
            with open(profile, 'rb') as f:
                config = tomllib.load(f)
            provider = config['model_providers'][config['model_provider']]
            assert provider['base_url'].startswith('http://127.0.0.1:')
            request = urllib.request.Request(provider['base_url'] + '/responses',
                data=json.dumps(dict(model=params['model'], reasoning={'effort': params['effort']},
                    input='Fixture turn', store=False, stream=True,
                    client_metadata={'thread_id': params['threadId']})).encode(),
                headers={'Authorization': 'Bearer ' + os.environ[provider['env_key']],
                    'Content-Type': 'application/json'})
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=10) as response:
                assert b'response.completed' in response.read()
        skill_loading = os.environ.get('FIXTURE_SKILL_LOADING')
        if skill_loading:
            assert 'The collaboration instructions in the Skill apply only to team runs.' in guide
            assert len(params['input']) == 2
            item = params['input'][1]
            if skill_loading == 'native':
                skill_file = os.path.join(os.environ['CODEX_HOME'], 'skills', 'theoremos-research', 'SKILL.md')
                assert item == {'type': 'skill', 'name': 'theoremos-research', 'path': skill_file}
            else:
                assert item['type'] == 'text' and 'explicit file loading' in item['text']
                skill_file = re.search(r'Read ("[^"]+") before research', item['text'])
                assert skill_file
                skill_file = json.loads(skill_file.group(1))
            with open(skill_file) as skill:
                assert 'name: theoremos-research' in skill.read()
            assert os.stat(skill_file).st_mode & 0o777 == 0o400
        query = os.environ.get('FIXTURE_CONTINUATION_QUERY')
        if query:
            prompt = params['input'][0]['text']
            command = next(value for value in re.findall(r'`([^`]+)`', prompt)
                           if 'continuation search --snapshot' in value)
            argv = shlex.split(command)
            result = subprocess.run(argv[:-1] + [query], capture_output=True, text=True, check=True)
            assert 'Fixture carryover research note' in result.stdout
        entry = os.environ.get('FIXTURE_KNOWLEDGE_ENTRY')
        if entry:
            prompt = params['input'][0]['text']
            command = next(value for value in re.findall(r'`([^`]+)`', prompt) if 'knowledge source --catalog' in value)
            argv = shlex.split(command)
            result = subprocess.run(argv[:-1] + [entry], capture_output=True, text=True, check=True)
            assert 'fixtureHistoricalIdentity' in result.stdout
        turn = params['clientUserMessageId']
        thread = params['threadId']
        plan=os.environ.get('FIXTURE_TURNS')
        n=1
        if plan:
            with open(plan,'a+') as ledger:
                ledger.seek(0)
                n=len(ledger.read().splitlines())+1
                ledger.write(turn+'\n')
            if n>1 and os.environ.get('FIXTURE_FIRST')=='reject':
                assert 'failed host acceptance' in params['input'][0]['text']
        first=os.environ.get('FIXTURE_FIRST') if n==1 else None
        if os.environ.get('FIXTURE_LIBRARY_REQUEST') and not request_library(tool, params['cwd'], params['input'][0]['text']):
            first = 'library'
        if os.environ.get('FIXTURE_REPLAY_PROOF') and not first:
            with open(os.path.join(params['cwd'],'.scratch/worker-project.json')) as f: project=json.load(f)['projectRelative']
            shutil.copyfile(os.environ['FIXTURE_REPLAY_PROOF'],os.path.join(params['cwd'],project,'Submission.lean'))
            result = subprocess.run([tool, 'check-lean', '--worktree', params['cwd'], '--file', 'Submission.lean', '--timeout-seconds','20'],capture_output=True,text=True)
            assert result.returncode == 0, (result.stdout, result.stderr)
        reply({'turn':{'id':turn,'status':'inProgress'}})
        if os.environ.get('FIXTURE_TURN_READY'):
            with open(os.environ['FIXTURE_TURN_READY'],'w') as marker: marker.write(str(os.getpid()))
            continue
        if secret := os.environ.get('FIXTURE_WEB_ACTIVITY_SECRET'):
            worktree = params['cwd']
            host = os.path.join(os.path.dirname(worktree), 'private-profile/config.toml')
            capability = os.environ['THEOREM_OS_MODEL_RELAY_CAPABILITY']
            send(method='item/completed', params=dict(threadId=thread, turnId=turn, item=dict(
                id='public-note', type='agentMessage', phase='commentary',
                text=f'\x1b[31mSolo progress\x1b[0m {worktree}/Submission.lean {host} {secret} {capability}')))
            send(method='item/completed', params=dict(threadId=thread, turnId=turn, item=dict(
                id='public-plan', type='plan', text='🧪' * 16_380 + ' abc ' + secret)))
            send(method='item/completed', params=dict(threadId=thread, turnId=turn, item=dict(
                id='private-note', type='reasoning', summary=['private fixture reasoning'], text='private fixture reasoning')))
            send(method='item/completed', params=dict(threadId=thread, turnId='old-turn', item=dict(
                id='stale-note', type='agentMessage', phase='commentary', text='stale fixture turn')))
        if first!='empty': send(method='item/completed',params=dict(threadId=thread,turnId=turn,item=dict(type='agentMessage',text='Offline replay ended.')))
        send(method='thread/tokenUsage/updated',params=dict(threadId=thread,turnId=turn,
            tokenUsage={'total':dict(inputTokens=3*n,cachedInputTokens=0,outputTokens=n,reasoningOutputTokens=0,totalTokens=4*n)}))
        send(method='turn/completed',params=dict(threadId=thread,turn=dict(id=turn,status='completed',items=[])))
