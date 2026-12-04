use serde_json::json;
use std::{collections::HashMap, fs, os::unix::fs::PermissionsExt, time::Duration};
use theoremos_solver::codex_session::{Session, TurnAction};
use tokio::time::Instant;
#[tokio::test]
async fn independent_native_session_binds_before_dispatch_and_drains_early_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let fake = temp.path().join("app-server");
    fs::write(&fake,r#"#!/usr/bin/python3
import json,sys
def send(**frame): print(json.dumps(frame),flush=True)
for line in sys.stdin:
 m=json.loads(line)
 method=m.get('method')
 p=m.get('params',{})
 if method=='initialize':
  assert p['capabilities'] is None
  send(id=m['id'], result={})
 elif method=='thread/start':
  send(id=m['id'],result=dict(thread={'id':'thread-1'},model='offline',reasoningEffort='high',approvalPolicy='never',activePermissionProfile={'id':'math-worker'}))
 elif method=='fs/watch' or method=='fs/unwatch':
  send(id=m['id'],result={'path':'/fixture'})
 elif method=='turn/start':
  assert p['threadId']=='thread-1' and p['approvalPolicy']=='never' and 'sandboxPolicy' not in p
  send(id='permission',method='item/commandExecution/requestApproval',params={})
  pending=m['id']
 elif m.get('id')=='permission':
  assert m['error']['code']==-32601
  send(method='turn/completed',params=dict(threadId='thread-1',turn={'id':'foreign','status':'failed'}))
  send(method='thread/tokenUsage/updated',params=dict(threadId='thread-1',turnId='t1',tokenUsage={'total':{'totalTokens':17}}))
  send(method='item/completed',params=dict(threadId='thread-1',turnId='t1',item={'type':'agentMessage','text':'done'}))
  send(method='turn/completed',params=dict(threadId='thread-1',turn={'id':'t1','status':'completed'}))
  send(id=pending,result={'turn':{'id':'t1'}})
"#).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut client = Session::launch(
        fake.to_str().unwrap(),
        &HashMap::from([("PATH".into(), String::new())]),
    )
    .unwrap();
    let identity=serde_json::from_value(json!({"model":"offline","effort":"high","isolated":false,"permissionProfile":"math-worker"})).unwrap();
    assert_eq!(client.open(json!({"model":"offline","config":{"default_permissions":"math-worker"},"approvalPolicy":"never"}),identity,None,deadline).await.unwrap(),"thread-1");
    let turn=serde_json::from_value(json!({"threadId":"thread-1","messageId":"local-id","cwd":"/fixture","model":"offline","effort":"high","message":"one","isolated":false,"skills":[]})).unwrap();
    let mut observed = vec![];
    assert_eq!(
        client
            .run(
                turn,
                Some(("watch", "/fixture")),
                deadline,
                |method, params| {
                    observed.push((method.to_string(), params.clone()));
                    Ok(TurnAction::Continue)
                }
            )
            .await
            .unwrap(),
        "completed"
    );
    assert_eq!(
        observed.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        [
            "turn/acknowledged",
            "thread/tokenUsage/updated",
            "item/completed",
            "turn/completed"
        ]
    );
    assert_eq!(observed[1].1["tokenUsage"]["total"]["totalTokens"], 17);
    client.stop().unwrap();
}

#[tokio::test]
async fn team_callbacks_can_call_the_same_peer_while_a_start_is_pending() {
    use serde_json::Value;
    use std::sync::{Arc, Mutex};
    use theoremos_solver::codex_session::{CallbackError, Connection, TeamHost};

    struct Host {
        notifications: Arc<Mutex<Vec<String>>>,
        deadline: Instant,
    }
    impl TeamHost for Host {
        async fn request(
            &self,
            params: Value,
            connection: Connection,
        ) -> Result<Value, CallbackError> {
            match params["operation"].as_str() {
                Some("attach") => {
                    let result = connection
                        .request(
                            "theoremos/agentControl/update",
                            json!({"sequence":7}),
                            self.deadline,
                        )
                        .await
                        .map_err(|_| CallbackError::Internal)?;
                    Ok(json!({"updated": result["acceptedSequence"]}))
                }
                Some("send") => Err(CallbackError::Input("unknown recipient".into())),
                _ => Err(CallbackError::Internal),
            }
        }
        fn notification(&self, method: &str, _: Value) {
            self.notifications.lock().unwrap().push(method.into());
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let executable = temp.path().join("team-peer");
    fs::write(&executable, r#"#!/usr/bin/python3
import json,sys
def send(**frame): print(json.dumps(frame),flush=True)
def callback(identifier, operation):
 send(id=identifier,method='theoremos/agentControl/request',params={
  'version':1,'sessionId':'lead','threadId':'member','operationId':identifier,'operation':operation,'payload':{}})
ack = {}
for line in sys.stdin:
 frame=json.loads(line)
 method,ident=frame.get('method'),frame.get('id')
 if method=='initialize':
  assert frame['params']['capabilities']['experimentalApi']
  send(id=ident,result={})
 elif method=='theoremos/agentControl/capabilities':
  send(id=ident,result={'version':1,'backend':'theoremos-host','nativeTools':True,'isolatedChildBootstrap':True})
 elif method=='thread/start':
  ack['start']=ident
  callback('host-attach','attach')
  send(id='approval',method='item/commandExecution/requestApproval',params={})
 elif ident=='approval':
  assert frame['error']['code']==-32601
  ack['permission_rejected']=True
 elif method=='theoremos/agentControl/update':
  ack['update']=ident
  send(method='turn/started',params={'threadId':'member'})
  callback('host-send','send')
 elif ident=='host-send':
  assert frame['error']=={'code':-32602,'message':'unknown recipient'}
  send(id=ack['update'],result={'acceptedSequence':7})
 elif ident=='host-attach':
  assert frame['result']=={'updated':7} and ack['permission_rejected']
  send(method='turn/completed',params={'threadId':'member'})
  send(id=ack['start'],result={'thread':{'id':'member'}})
 elif method=='first':
  ack['first']=ident
 elif method=='second':
  send(id=ident,result={'reply':'second'})
  send(id=ack['first'],result={'reply':'first'})
"#).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let notifications = Arc::new(Mutex::new(Vec::new()));
    let team = Session::launch_team(
        executable.to_str().unwrap(),
        &HashMap::new(),
        None,
        Host {
            notifications: notifications.clone(),
            deadline,
        },
    )
    .unwrap();
    let connection = team.connection();
    connection.initialize(deadline).await.unwrap();
    let result = connection
        .request("thread/start", json!({}), deadline)
        .await
        .unwrap();
    assert_eq!(result["thread"]["id"], "member");
    assert_eq!(
        *notifications.lock().unwrap(),
        ["turn/started", "turn/completed"]
    );
    // Register explicitly in first/second order, but require replies in reverse order.
    let (first, second) = tokio::join!(biased;
        connection.request("first", json!({}), deadline),
        connection.request("second", json!({}), deadline)
    );
    assert_eq!(first.unwrap()["reply"], "first");
    assert_eq!(second.unwrap()["reply"], "second");
    team.stop().await.unwrap();
    assert_eq!(
        connection
            .request("after-stop", json!({}), deadline)
            .await
            .unwrap_err(),
        "math_codex_transport_closed:closing"
    );
}

#[tokio::test]
async fn team_eof_cancels_pending_callbacks_and_requests_before_stop_returns() {
    use serde_json::Value;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use theoremos_solver::codex_session::{CallbackError, Connection, TeamHost};

    struct Host(Arc<AtomicBool>);
    struct CallbackGuard(Arc<AtomicBool>);
    impl Drop for CallbackGuard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    impl TeamHost for Host {
        async fn request(&self, _: Value, connection: Connection) -> Result<Value, CallbackError> {
            let _guard = CallbackGuard(self.0.clone());
            connection
                .notify("fixture/callbackStarted", json!({}))
                .unwrap();
            std::future::pending().await
        }
        fn notification(&self, _: &str, _: Value) {}
    }
    let temp = tempfile::tempdir().unwrap();
    let executable = temp.path().join("disconnected-peer");
    fs::write(&executable, r#"#!/usr/bin/python3
import json,sys
for line in sys.stdin:
 frame=json.loads(line)
 if frame['method']=='thread/start':
  print(json.dumps({'id':'attach','method':'theoremos/agentControl/request','params':{
   'version':1,'sessionId':'lead','threadId':'member','operationId':'attach','operation':'attach','payload':{}}}),flush=True)
 elif frame['method']=='fixture/callbackStarted':
  sys.exit(0)
"#).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let team = Session::launch_team(
        executable.to_str().unwrap(),
        &HashMap::new(),
        None,
        Host(cancelled.clone()),
    )
    .unwrap();
    let connection = team.connection();
    let result = connection
        .request(
            "thread/start",
            json!({}),
            Instant::now() + Duration::from_secs(5),
        )
        .await;
    assert_eq!(
        result.unwrap_err(),
        "math_codex_transport_closed:stdout_eof"
    );
    team.stop().await.unwrap();
    assert!(cancelled.load(Ordering::Acquire));
}

#[tokio::test]
async fn bound_team_turns_wait_for_their_own_terminal_and_writer_release() {
    use serde_json::Value;
    use std::sync::Arc;
    use theoremos_solver::codex_session::{CallbackError, Connection, TeamHost};
    use tokio::sync::Notify;

    struct Host(Arc<Notify>);
    impl TeamHost for Host {
        async fn request(&self, params: Value, _: Connection) -> Result<Value, CallbackError> {
            if params["operation"] == "releaseTurn" {
                self.0.notified().await;
            }
            Ok(json!({"result":{"admitted":true}}))
        }
        fn notification(&self, _: &str, _: Value) {}
    }
    let temp = tempfile::tempdir().unwrap();
    let fake = temp.path().join("peer");
    fs::write(&fake, r#"#!/usr/bin/python3
import json,sys
def send(**frame): print(json.dumps(frame),flush=True)
def control(op, tid, thread,session):
 send(id=op,method='theoremos/agentControl/request',params={'version':1,'sessionId':session,
  'threadId':thread,'operation':op,'operationId':op,
  'payload':{'turnId':tid,'outcome':{'turnId':tid}}})
for line in sys.stdin:
 f=json.loads(line)
 method,p=f.get('method'),f.get('params',{})
 if method=='initialize':
  send(id=f['id'],result={})
 elif method=='theoremos/agentControl/capabilities':
  send(id=f['id'],result={'version':1,'backend':'theoremos-host','nativeTools':True,'isolatedChildBootstrap':True})
 elif method in ['thread/start','theoremos/agentControl/start']:
  child=method!='thread/start'
  thread='member' if child else 'lead'
  session='lead'
  info={'sessionId':session,'agent':{'threadId':thread},'configSnapshot':{'fullAccess':False,'permissionProfile':{'type':'managed'}}}
  result={'thread':{'id':thread},'model':'offline','reasoningEffort':'high','approvalPolicy':'never','activePermissionProfile':{'id':'math-worker'}}
  if child:
   assert p['resume']['threadId']==thread and p['resume']['excludeTurns'] is True and 'dynamicTools' not in p['resume']
   assert p['bootstrap']['initialHistory']=='parent history' and p['bootstrap']['hostOverrides']['dynamicTools']==[]
   info['agent']['metadata'] = {'agentPath':'/root/member'}
   result.update({'activePermissionProfile':None,'agentControl':info})
  send(id=f['id'],result=result)
 elif method=='theoremos/agentControl/snapshot':
  assert p['threadId']==thread
  send(id=f['id'],result=info)
 elif method in ['turn/start','theoremos/agentControl/input']:
  if child:
   assert p['author']=='/root' and p['startOptions']['parentTurnId']=='previous' and p['contextItems'][0]['content'][0]['text']=='host context'
  else:
   assert p['input'][0]['text']=='host context' and p['threadId']==thread
  turn='t1'
  control('admitTurn',turn,thread,session)
  send(method='turn/completed',params={'threadId':'foreign','turn':{'id':turn,'status':'failed'}})
  send(method='turn/completed',params={'threadId':thread,'turn':{'id':'previous','status':'failed'}})
  send(method='turn/completed',params={'threadId':thread,'turn':{'id':turn,'status':'completed'}})
  control('turnFinished',turn,thread,session)
  control('releaseTurn',turn,thread,session)
  send(id=f['id'],result={'turn':{'id':turn},'threadId':thread})
"#).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let run = |child: bool, captured_path: &'static str| {
        let fake = fake.clone();
        async move {
            let release = Arc::new(Notify::new());
            let team = Session::launch_team(
                fake.to_str().unwrap(),
                &HashMap::new(),
                None,
                Host(release.clone()),
            )
            .unwrap();
            let conn = team.connection();
            conn.initialize(deadline).await.unwrap();
            let bootstrap = child.then(|| json!({"threadId":"member","sessionId":"lead","initialHistory":"parent history","source":{"subagent":{"thread_spawn":{"agent_path":captured_path}}}}));
            let opened = conn.open_thread(
                json!({"model":"offline","developerInstructions":"writer","dynamicTools":[],"excludeTurns":true}),
                json!({"model":"offline","effort":"high","isolated":false,"permissionProfile":"math-worker"}),
                child.then_some("member"), bootstrap, deadline,
            ).await;
            if child && captured_path != "/root/member" {
                assert_eq!(opened.unwrap_err(), "math_team_native_start_path_changed");
                team.stop().await.unwrap();
                return;
            }
            let (id, snapshot) = opened.unwrap();
            assert_eq!(id, if child { "member" } else { "lead" });
            assert_eq!(snapshot["agent"]["threadId"], id);
            let turn = if child {
                conn.member_input(
                    json!({"author":"/root","startOptions":{"parentTurnId":"previous"},"input":{}}),
                    "host context",
                    true,
                    vec![],
                    deadline,
                )
                .await
            } else {
                let spec = serde_json::from_value(
                    json!({"threadId":id,"messageId":"msg","cwd":"/fixture","model":"offline",
                    "effort":"high","message":"host context","isolated":false,"skills":[]}),
                )
                .unwrap();
                conn.start_turn(spec, deadline).await
            }
            .unwrap();
            assert_eq!(turn.id(), "t1");
            assert!(
                matches!(conn.member_input(json!({}),"second",false,vec![],deadline).await,
                Err(message) if message == "math_codex_turn_already_running")
            );
            let wait = turn.wait(deadline);
            tokio::pin!(wait);
            assert!(
                tokio::time::timeout(Duration::from_millis(50), &mut wait)
                    .await
                    .is_err()
            );
            release.notify_one();
            assert_eq!(wait.await.unwrap(), json!({"id":"t1","status":"completed"}));
            team.stop().await.unwrap();
        }
    };
    tokio::join!(
        run(false, "/root"),
        run(true, "/root/member"),
        run(true, "/root/different")
    );
}
