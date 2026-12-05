"""Exercise a frozen catalog through the same shell tool a proof agent sees."""

import json
from pathlib import Path
import re
import shlex
import subprocess


def request_library(binary, worktree, prompt="", member=False):
    worktree = Path(worktree)
    context = json.loads((worktree / "LIBRARY.json").read_text())
    tool = [binary, "library"]
    work = ["--worktree", worktree]
    name = "FixtureLibrary.exchange"
    command = tool + [
        "request", "--name", name,
        "--reason", "Apply the equality after unfolding FixtureLibrary.shift.",
    ] + work
    requested = worktree / "LIBRARY_REQUEST.json"

    if member:
        assert context.get("requestInstallation") is False, context
        denied = subprocess.run(command, capture_output=True, text=True)
        assert denied.returncode != 0 and "math_library_request_lead_required" in denied.stderr, denied
        assert not requested.exists()
        return True

    source = json.loads(subprocess.check_output(tool + ["get", "--name", name] + work, text=True))
    assert source["schema"] == "theorem-os.library-source.v1" and source["source"]["complete"], source
    receipt = json.loads(subprocess.check_output(command, text=True))
    if source["installation"] == "installed-frozen":
        assert receipt["status"] == "already-installed", receipt
        assert not requested.exists()
        assert "Submission/Library/FixtureLibrary/Shift.lean" in context["frozenFiles"], context
        command = next(value for value in re.findall(r"\x60([^\x60]+)\x60", prompt)
                       if "continuation search --snapshot" in value)
        query = shlex.split(command)
        result = subprocess.check_output(query[:-1] + ["Fixture library continuation note"], text=True)
        assert "Fixture library continuation note" in result, result
        return True

    assert source["installation"] == "not-installed", source
    assert receipt["status"] == "queued", receipt
    stored = json.loads(requested.read_text())
    assert stored["names"] == [name], stored
    assert stored["problemReceiptDigest"] == context["problemReceiptDigest"], stored
    (worktree / "RESEARCH.md").write_text(
        "Fixture library continuation note. Use FixtureLibrary.exchange with its frozen dependency.\n"
    )
    return False
