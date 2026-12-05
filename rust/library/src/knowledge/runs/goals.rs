//! Export original targets only after the saved final kernel evaluation.
use super::*;
use crate::knowledge::archive::locate;

pub(super) fn accepted(
    reader: &mut Reader,
    state: &Value,
    result: &Value,
    file: &Path,
    state_digest: &str,
    builder: &mut Builder,
) -> Result<()> {
    let problem = &state["problem"];
    let contract = &problem["contract"];
    let evaluation = &result["evaluator"];
    let checked = &evaluation["verification"];
    let solver_check = &state["check"];
    let bad_receipt = || error("accepted_receipt_mismatch");
    if result["schema"] != "deepscientist.math.run.v2"
        || result["stateFile"].as_str() != file.to_str()
        || result["runId"] != state["runId"]
        || result["problemId"] != contract["problemId"]
        || result["completion_signal_valid"] != true
        || evaluation["method"] != "host-lean-kernel-all-targets"
        || evaluation["status"] != "passed"
        || result["solution_commit"] != checked["commit"]
        || solver_check["commit"] != checked["commit"]
        || solver_check["sourceDigest"] != checked["sourceDigest"]
        || solver_check.get("packageSourceDigest") != checked.get("packageSourceDigest")
        || !oid(&checked["commit"])
        || !theoremos_solver::proof::bound(problem, solver_check)
        || !theoremos_solver::proof::bound(problem, checked)
    {
        return Err(bad_receipt());
    }
    for row in arr(&checked["verification"]["results"]) {
        let path = text(row, "proofPath")?;
        let name = text(row, "theoremName")?;
        let files = reader.files(state, checked, path, None)?;
        let source = files[path].as_str().ok_or_else(bad_receipt)?;
        let location = locate(source, name)?;
        if row["proofHash"] != hash(source)
            || row["sourceDeclarationHash"] != hash(&location.declaration_type)
        {
            return Err(bad_receipt());
        }
        let details = json!({
            "name":name,"file":path,"type":row["elaboratedDeclarationType"],
            "typeKind":"closed-task-type",
            "kind":if location.kind == "definition" {"definition"} else {"goal"},
            "description":text(contract,"informalStatement")?,
            "premises":arr(&contract["assumptions"]).iter().filter_map(Value::as_str).collect::<Vec<_>>(),
            "dependencies":{"statement":[],"proof":[],"tasks":[],"coverage":"unavailable"}
        });
        let origin = json!({
            "kind":"solver-check","source":file,"sourceDigest":state_digest,
            "sourceCommit":checked["commit"],"checkedCommit":checked["commit"],"runId":state["runId"],
            "environmentDigest":state["environmentDigest"],"problemReceiptDigest":problem["receiptDigest"],
            "problemId":contract["problemId"],"receiptIds":[row["receiptId"]]
        });
        let context = builder.context(files);
        builder.add(
            details,
            &context,
            &source[location.start..location.end],
            &origin,
        );
    }
    Ok(())
}
