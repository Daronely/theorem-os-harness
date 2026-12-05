#!/usr/bin/python3
"""Local AgentControl peer used by the installed CLI integration test."""
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tomllib
import traceback
import urllib.request
if os.environ.get("FIXTURE_LIBRARY_REQUEST"):
    import runpy
    request_library = runpy.run_path(str(Path(__file__).with_name("native-library-request.py")))["request_library"]

ROOT = "offline-team-root"
thread = ROOT
agent_path = "/root"
turn = None
spawned_child = None
received = set()
worktree = None
planning = False
handoff = os.environ.get("FIXTURE_TEAM_HANDOFF")
sub2api = os.environ.get("FIXTURE_TEAM_SUB2API")
if os.environ.get("FIXTURE_WEB_ACTIVITY_SECRET"):
    def write_fixture_error(kind, error, frames):
        # The solver discards backend stderr. Preserve failures in this disposable peer's profile.
        with (Path(os.environ["CODEX_HOME"]) / "fixture-error.txt").open("w") as log:
            traceback.print_exception(kind, error, frames, file=log)
            if isinstance(error, subprocess.CalledProcessError) and error.stderr:
                print(error.stderr, file=log)

    sys.excepthook = write_fixture_error
if sub2api:
    assert "SUB2API_WESTLAKE_API_KEY" not in os.environ
    profile_dir = Path(os.environ["CODEX_HOME"])
    profile = tomllib.loads((profile_dir / "config.toml").read_text())
    catalog = Path(profile["model_catalog_json"])
    assert catalog.parent == profile_dir
    assert json.loads(catalog.read_text())["models"][0]["multi_agent_version"] == "v2"
    provider = profile["model_providers"]["sub2api"]
    assert "auth" not in provider and provider["base_url"] != "http://127.0.0.1:8080/v1"
    cap = os.environ[provider["env_key"]]
    assert cap != "fixture-host-credential"

def request_model():
    request = urllib.request.Request(
        provider["base_url"] + "/responses",
        data=json.dumps(dict(model="deepseek-flash", reasoning={"effort": "high"},
            input="Fixture turn", store=False, stream=True, client_metadata={"thread_id": thread})).encode(),
        headers={"Authorization": "Bearer " + cap, "Content-Type": "application/json"},
    )
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=10) as response:
        assert b"response.completed" in response.read()

def send(**frame):
    print(json.dumps(frame), flush=True)

def report(operation, operation_id=None, **extra):
    identifier = operation_id or operation
    send(id="peer-" + identifier, method="theoremos/agentControl/request", params=dict(
        version=1, sessionId=ROOT, threadId=thread, operationId=thread + "-" + identifier,
        operation=operation, payload=dict(threadId=thread, sessionId=ROOT, **extra)))

def message(text, mode="queueOnly"):
    return {"kind": "message", "mode": mode, "message": {"kind": "plaintext", "text": text}}

def finish():
    if secret := os.environ.get("FIXTURE_WEB_ACTIVITY_SECRET"):
        role = "Lead" if thread == ROOT else "Member"
        host = worktree.parent / "private-profile/config.toml"
        send(method="item/completed", params=dict(threadId=thread, turnId=turn,
            item=dict(id="public-note", type="agentMessage", phase="commentary",
                text=f"\x1b[31m{role} progress\x1b[0m {worktree}/Submission.lean {host} {secret} {cap}")))
        send(method="item/completed", params=dict(threadId=thread, turnId=turn,
            item=dict(id="private-note", type="reasoning", summary=["private fixture reasoning"],
                text="private fixture reasoning")))
        send(method="item/completed", params=dict(threadId=thread, turnId="old-turn",
            item=dict(id="stale-note", type="agentMessage", phase="commentary", text="stale fixture turn")))
    send(method="item/completed", params=dict(threadId=thread, turnId=turn,
        item=dict(id="no-proof", type="agentMessage", text="Research saved.")))
    send(method="turn/completed", params=dict(threadId=thread, turn=dict(id=turn, status="completed", items=[])))
    report("turnFinished", "finish-" + turn, outcome=dict(turnId=turn, threadId=thread, status={"completed": None}))
    report("releaseTurn", "release-" + turn, turnId=turn)

def team_tool(operation, **arguments):
    send(id="team-" + operation, method="item/tool/call", params=dict(threadId=thread,
        turnId=turn, tool="theoremos_team", callId=operation, arguments=dict(operation=operation, **arguments)))

def tool_result(frame):
    assert frame["result"]["success"], frame
    return json.loads(frame["result"]["contentItems"][0]["text"])

def save_proof():
    project = json.loads((worktree / ".scratch/worker-project.json").read_text())["projectRelative"]
    shutil.copyfile(os.environ["FIXTURE_TEAM_PROOF"], worktree / project / "Submission.lean")
    if os.environ.get("FIXTURE_TEAM_LEAN_CHECK"):
        binary = worktree.parent / "worker-tools/math.native"
        if not binary.exists():
            match = re.search(r"'([^']+/math\.native)' check-lean", config["developerInstructions"])
            assert match
            binary = Path(match.group(1))
        result = subprocess.run([binary, "check-lean", "--worktree", worktree, "--file",
                                 "Submission.lean", "--timeout-seconds",
                                 os.environ.get("FIXTURE_TEAM_LEAN_CHECK_SECONDS", "20")], capture_output=True)
        if result.returncode != 0:
            (worktree / ".scratch/team-lean-check.log").write_bytes(result.stdout + b"\n" + result.stderr)
        assert result.returncode == 0, (result.stdout, result.stderr)
        assert json.loads(result.stdout)["exitCode"] == 0, result.stdout

for line in sys.stdin:
    frame = json.loads(line)
    method, params = frame.get("method"), frame.get("params", {})
    identifier = frame.get("id")
    if worktree is not None and not planning:
        with open(worktree / ".scratch/peer.jsonl", "a") as log:
            log.write(json.dumps([method, identifier, frame.get("error")]) + "\n")
    def reply(result):
        send(id=identifier, result=result)

    if method == "initialize":
        reply({})
    elif method == "theoremos/agentControl/capabilities":
        reply(dict(version=1, backend="theoremos-host", nativeTools=True, isolatedChildBootstrap=True))
    elif method in ("thread/start", "thread/resume", "theoremos/agentControl/start"):
        start = frame
        config = params.get("thread") or params.get("resume") or params
        worktree = Path(config["cwd"])
        bootstrap = params.get("bootstrap")
        resuming_root = method == "thread/resume" and not bootstrap
        planning = os.environ.get("FIXTURE_TEAM_APPROVAL") and method == "thread/start"
        if planning:
            assert config["dynamicTools"][0]["name"] == "theoremos_team"
        if bootstrap:
            assert bootstrap["hostOverrides"]["workspaceRelocation"] == {
                "from": bootstrap["config"]["cwd"], "to": config["cwd"],
            }
            thread = bootstrap["threadId"]
            agent_path = bootstrap["source"]["subagent"]["thread_spawn"]["agent_path"]
        report("attach")
    elif identifier == "peer-attach":
        metadata = dict(agentPath=agent_path, agentId=thread)
        send(id=start["id"], result=dict(thread={"id": thread}, model=config["model"],
            modelProvider="sub2api" if sub2api else "offline_fixture", reasoningEffort=config["config"]["model_reasoning_effort"],
            approvalPolicy="never", activePermissionProfile={"id": "math-worker"},
            agentControl=dict(sessionId=ROOT, agent=dict(threadId=thread, metadata=metadata, status="idle"),
                configSnapshot=dict(model=config["model"], fullAccess=False, permissionProfile={"type": "managed"}))))
    elif method in ("fs/watch", "fs/unwatch"):
        reply({"path": params.get("path", "/")})
    elif method in ("turn/start", "theoremos/agentControl/input"):
        entry = os.environ.get("FIXTURE_KNOWLEDGE_ENTRY")
        if entry:
            instructions = params["input"][0]["text"] if thread == ROOT else config["developerInstructions"]
            command = next(value for value in re.findall(r"`([^`]+)`", instructions) if "knowledge source --catalog" in value)
            argv = shlex.split(command)
            result = subprocess.run(argv[:-1] + [entry], capture_output=True, text=True, check=True)
            assert "fixtureHistoricalIdentity" in result.stdout
        if os.environ.get("FIXTURE_TEAM_CONTINUATION"):
            prompt = (params["input"][0]["text"] if thread == ROOT else config["developerInstructions"])
            command = next(value for value in re.findall(r"`([^`]+)`", prompt) if "continuation read --snapshot" in value)
            argv = shlex.split(command)
            result = subprocess.run(argv[:-1] + ["previous-version"], capture_output=True, text=True, check=True)
            assert "Fixture carryover research note" in result.stdout, result.stdout
            assert (worktree / "generated/problem/Submission.lean").read_text().count("Fixture carryover research note") == 0
        profile = os.environ.get("FIXTURE_TEAM_PROFILE")
        if profile:
            if thread == ROOT:
                text = params["input"][0]["text"]
                assert "User-preferred member profiles: D064" in text, text
                assert "asset:fixture-expert" in text and "Private fixture knowledge" not in text, text
                skill = next(item for item in params["input"] if item["type"] == "skill")
                assert Path(skill["path"]).is_file(), skill
            else:
                text = params["contextItems"][0]["content"][0]["text"]
                assert "Profile D064" in text and "Private fixture knowledge" in text, text
                skill = Path(config["developerInstructions"].split("Read the pinned research Skill at ", 1)[1].split(". Resolve ", 1)[0])
                assert (skill.parent / "references/domain-experts.md").is_file(), skill
        turn = params.get("clientUserMessageId") or "offline-child-turn"
        reply(dict(turn=dict(id=turn, status="inProgress"), threadId=thread, submissionId=turn, accepted=True))
        report("admitTurn", "admit-" + turn, turnId=turn)
        if sub2api:
            assert config["config"]["model_catalog_json"] == str(catalog)
            request_model()
        if os.environ.get("FIXTURE_LIBRARY_REQUEST"):
            match = re.search(r"'([^']+/math\.native)' (?:check-lean|library get)", config["developerInstructions"])
            assert match, config["developerInstructions"]
            prompt = params["input"][0]["text"] if thread == ROOT else ""
            if not request_library(match.group(1), worktree, prompt, member=thread != ROOT):
                finish()
                continue
        if thread == ROOT:
            if resuming_root and (resume_file := os.environ.get("FIXTURE_TEAM_INTERRUPT")):
                child = Path(resume_file).read_text()
                report("ensureChildLoaded", parent=ROOT, child=child)
                continue
            source = {"subagent": {"thread_spawn": {"parent_thread_id": ROOT, "agent_path": "/root/analyst", "depth": 1}}}
            report("spawn", caller=ROOT, source=source,
                bootstrap=dict(version=1, sessionId=ROOT, threadId=None, source=source, initialHistory="New",
                    config=dict(cwd=config["cwd"], model=config["model"], reasoningEffort=config["config"]["model_reasoning_effort"])),
                input=message(("Profiles: D064, asset:fixture-expert\n" if profile else "") + "Inspect the public assignment and report.", "triggerTurn"),
                startOptions={"parentTurnId": turn})
    elif identifier == "peer-spawn":
        if planning:
            assert "math_team_plan_approval_required" in frame["error"]["message"], frame
            project = json.loads((worktree / ".scratch/worker-project.json").read_text())["projectRelative"]
            try:
                with (worktree / project / "Submission.lean").open("r+"):
                    raise AssertionError("writer had access before approval")
            except OSError as error:
                assert error.errno == 30, error
            send(id="plan-tool", method="item/tool/call", params=dict(threadId=thread, turnId=turn, tool="theoremos_team", callId="plan",
                arguments=dict(operation="publish_plan", goals=[dict(theoremName=name, objective="Prove " + name)
                    for name in os.environ.get("FIXTURE_TEAM_PLAN_TARGETS", "Tutorial.add_zero,Tutorial.zero_add").split(",")],
                    investigations=["Check Nat induction lemmas."])))
            continue
        assert not frame.get("error"), frame
        spawned_child = frame["result"]["result"]["agent"]["threadId"]
        report("send", "question", caller=ROOT, target={"kind":"id","threadId":spawned_child},input=message("Did you receive the assignment?"))
    elif method == "theoremos/agentControl/update":
        assert params["version"] == 1
        reply({"acceptedSequence": params["sequence"]})
        for mail in params.get("mailbox", []):
            if mail["id"] in received:
                raise RuntimeError("duplicate delivery")
            received.add(mail["id"])
            text = mail.get("message", {}).get("text")
            if thread != ROOT and text == "Did you receive the assignment?":
                report("send", "answer", caller=thread, target={"kind":"id","threadId":ROOT},input=message("I received the assignment."))
            elif thread == ROOT and text == "I received the assignment.":
                # Replay the original operation ID, then await its already-recorded result.
                report("send","question",caller=ROOT,target={"kind":"id","threadId":spawned_child},input=message("Did you receive the assignment?"))
            elif thread == ROOT and handoff and text.startswith("Host checked helper delivery "):
                assert handoff == "valid", text
                delivery_id = text.split()[4].removesuffix(".")
                team_tool("inspect", deliveryId=delivery_id)
            elif thread == ROOT and handoff and text.startswith("Host rejected the helper delivery "):
                assert handoff == "wrong-type" and "kernel type differs" in text, text
                save_proof()
                finish()
    elif identifier == "peer-answer":
        assert not frame.get("error"), frame
        if handoff:
            project = json.loads((worktree / ".scratch/worker-project.json").read_text())["projectRelative"]
            source = worktree / project / "Submission.lean"
            helper = "theorem helper (n : Nat) : 0 + n = n := by exact Nat.zero_add n\n\n"
            source.write_text(source.read_text().replace("theorem add_zero", helper + "theorem add_zero"))
            expected_type = "∀ n : Nat, 0 + n = n" if handoff == "valid" else "∀ n : Nat, n + 0 = n"
            team_tool("submit", summary="A helper for zero addition.", declarations=[
                dict(file="Submission.lean", name="Tutorial.helper", type=expected_type)
            ])
            continue
        finish()
    elif identifier == "team-submit":
        assert tool_result(frame)["status"] == "pending-writer-stop", frame
        finish()
    elif identifier == "team-inspect":
        detail = tool_result(frame)
        assert detail["verification"]["status"] == "kernel_verified", detail
        assert detail["declarations"][0]["name"] == "Tutorial.helper", detail
        save_proof()
        team_tool("adopt", deliveryId=detail["id"])
    elif identifier == "team-adopt":
        assert tool_result(frame)["adoption"]["status"] == "queued", frame
        finish()
    elif identifier == "plan-tool":
        assert frame["result"]["success"], frame
        detail = json.loads(frame["result"]["contentItems"][0]["text"])
        assert detail["status"] == "pending", detail
        finish()
    elif identifier == "peer-ensureChildLoaded":
        assert not frame.get("error"), frame
        save_proof()
        finish()
    elif identifier == "peer-question" and len(received) > 0 and turn is not None:
        assert not frame.get("error"), frame
        if handoff:
            continue
        if interrupted := os.environ.get("FIXTURE_TEAM_INTERRUPT"):
            (worktree / ".scratch/team-interrupt-ready").write_text(spawned_child)
            continue
        if os.environ.get("FIXTURE_TEAM_PROOF"):
            save_proof()
        finish()
        turn = None
    elif method == "turn/interrupt":
        reply({})
