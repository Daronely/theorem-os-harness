#!/usr/bin/python3
import json, os, re, shutil, subprocess, sys
import shlex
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
        reply(dict(thread={'id':'offline-fixture-thread'},model=params['model'],modelProvider='offline_fixture',
            reasoningEffort=params['config']['model_reasoning_effort'],approvalPolicy=params['approvalPolicy'],
            activePermissionProfile={'id':params['config']['default_permissions']}))
    elif method == 'turn/interrupt': reply({})
    elif method in ['fs/watch', 'fs/unwatch']: reply({'path':params.get('path','/')})
    elif method == 'turn/start':
        assert params['approvalPolicy'] == 'never' and 'sandboxPolicy' not in params
        assert params['input'][0]['type'] == 'text' and 'Original problem:' in params['input'][0]['text']
        query = os.environ.get('FIXTURE_CONTINUATION_QUERY')
        if query:
            prompt = params['input'][0]['text']
            command = next(value for value in re.findall(r'`([^`]+)`', prompt)
                           if 'continuation search --snapshot' in value)
            argv = shlex.split(command)
            result = subprocess.run(argv[:-1] + [query], capture_output=True, text=True, check=True)
            assert 'Fixture carryover research note' in result.stdout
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
        if os.environ.get('FIXTURE_REPLAY_PROOF') and not first:
            with open(os.path.join(params['cwd'],'.scratch/worker-project.json')) as f: project=json.load(f)['projectRelative']
            shutil.copyfile(os.environ['FIXTURE_REPLAY_PROOF'],os.path.join(params['cwd'],project,'Submission.lean'))
            result = subprocess.run([tool, 'check-lean', '--worktree', params['cwd'], '--file', 'Submission.lean', '--timeout-seconds','20'],capture_output=True,text=True)
            assert result.returncode == 0, (result.stdout, result.stderr)
        reply({'turn':{'id':turn,'status':'inProgress'}})
        if os.environ.get('FIXTURE_TURN_READY'):
            with open(os.environ['FIXTURE_TURN_READY'],'w') as marker: marker.write(str(os.getpid()))
            continue
        if first!='empty': send(method='item/completed',params=dict(threadId=thread,turnId=turn,item=dict(type='agentMessage',text='Offline replay ended.')))
        send(method='thread/tokenUsage/updated',params=dict(threadId=thread,turnId=turn,
            tokenUsage={'total':dict(inputTokens=3*n,cachedInputTokens=0,outputTokens=n,reasoningOutputTokens=0,totalTokens=4*n)}))
        send(method='turn/completed',params=dict(threadId=thread,turn=dict(id=turn,status='completed',items=[])))
