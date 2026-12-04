//! Score immutable labels and keep optional saved falsity annotations separate.
use super::*;
use sha2::{Digest, Sha256};

fn rate(numerator: usize, denominator: usize) -> Value {
    json!({"numerator":numerator,"denominator":denominator,"rate":(denominator!=0).then(||numerator as f64/denominator as f64)})
}
fn metrics(cases: &[&Value], decisions: &HashMap<&str, &Value>) -> Value {
    let mut counts = [[0usize; 3]; 2];
    let mut absent = 0;
    let mut compile = [0usize; 3];
    let mut toolchains = serde_json::Map::new();
    for &case in cases {
        let d = decisions.get(text(&case["caseId"])).copied();
        if d.is_none() {
            absent += 1
        }
        let d = d.unwrap_or(&Value::Null);
        let label = usize::from(case["label"] != "correct");
        let verdict = match text(&d["verdict"]) {
            "approved" => 0,
            "changes_requested" => 1,
            _ => 2,
        };
        counts[label][verdict] += 1;
        compile[match text(&d["compileStatus"]) {
            "pass" => 0,
            "fail" => 1,
            _ => 2,
        }] += 1;
        if let Some(t) = d["compilation"]["toolchain"].as_str() {
            let n = toolchains.get(t).and_then(Value::as_u64).unwrap_or(0);
            toolchains.insert(t.into(), (n + 1).into());
        }
    }
    let [[ta, fr, up], [fa, tr, un]] = counts;
    let positives = ta + fr + up;
    let negatives = fa + tr + un;
    let approvals = ta + fa;
    let rejections = tr + fr;
    let unknown = up + un;
    let total = cases.len();
    let [pass, fail, missing] = compile;
    json!({"cases":total,"sourceFamilies":cases.iter().map(|v|text(&v["splitGroupSha256"])).collect::<HashSet<_>>().len(),
        "positives":positives,"negatives":negatives,"recordedDecisions":total-absent,"missingDecisions":absent,"approvals":approvals,"rejections":rejections,"unknown":unknown,
        "trueAcceptances":ta,"falseAcceptances":fa,"trueRejections":tr,"falseRejections":fr,"compilePass":pass,"compileFail":fail,"compileUnknown":missing,"compileToolchains":toolchains,
        "upstreamLabelAgreement":rate(ta+tr,total),"upstreamLabelAgreementAmongDecided":rate(ta+tr,approvals+rejections),
        "falseAcceptanceAmongNegatives":rate(fa,negatives),"falseAcceptanceAmongDecidedNegatives":rate(fa,fa+tr),"contaminationAmongApprovals":rate(fa,approvals),
        "falseRejectionAmongPositives":rate(fr,positives),"falseRejectionAmongDecidedPositives":rate(fr,fr+ta),"unknownRate":rate(unknown,total),"coverage":rate(approvals+rejections,total),
        "compileRate":rate(pass,total),"compileCoverage":rate(pass+fail,total),"compilePassAmongObserved":rate(pass,pass+fail)})
}
fn checked_file(base: &Path, entry: &Value) -> Result<Value> {
    let path = io::resolve(&base.join(text(&entry["file"])))?;
    let digest = format!("{:x}", Sha256::digest(io::bytes(&path, MAX_BYTES)?));
    if entry["sha256"] != digest {
        return Err("formalization_adjudication_evidence_changed".into());
    }
    Ok(json!({"file":path,"sha256":digest}))
}
fn adjudications(
    prepared: &Prepared,
    path: &Path,
    metadata: &HashMap<&str, &Value>,
) -> Result<Value> {
    let path = io::resolve(path)?;
    let raw = io::text(&path, MAX_BYTES)?;
    let saved = schema("evalAdjudications", &decoded(&raw)?)?;
    if saved["bundleDigest"] != prepared.digest {
        return Err("formalization_adjudication_bundle_mismatch".into());
    }
    let base = path.parent().unwrap();
    let mut seen = HashSet::new();
    let mut records = Vec::new();
    for r in saved["records"].as_array().unwrap() {
        let id = text(&r["caseId"]);
        if !seen.insert(id) {
            return Err("formalization_adjudication_duplicate".into());
        }
        let m = metadata
            .get(id)
            .ok_or("formalization_adjudication_case_unknown")?;
        if r["inputDigest"] != m["inputDigest"] {
            return Err("formalization_adjudication_input_mismatch".into());
        }
        let mut r = r.clone();
        r["upstreamLabel"] = m["label"].clone();
        let e = &mut r["evidence"];
        for k in ["certificate", "processRecord"] {
            e[k] = checked_file(base, &e[k])?
        }
        if let Some(files) = e.get_mut("files").and_then(Value::as_array_mut) {
            for f in files {
                *f = checked_file(base, f)?
            }
        }
        records.push(r);
    }
    Ok(
        json!({"schema":"theorem-os.formalization-candidate-truth-evidence.v1","bundleDigest":prepared.digest,"adjudicationsSha256":hash(&raw),
    "evidence":"saved-host-records-not-replayed","modelInvoked":false,"leanReplayed":false,"certificateMeaningVerified":false,"semanticTruthCertified":false,
    "fidelity":"not-assessed","upstreamLabelsChanged":false,
    "interpretation":"Linked file hashes and case identities were checked. Findings are saved candidate-falsity records; Lean was not replayed and certificate meaning was not verified. Candidate falsity alone does not establish mistranslation, adjudicate source fidelity, replace upstream labels or produce corrected accuracy.",
    "counts":{"totalCases":metadata.len(),"recordedCases":records.len(),"unrecordedCases":metadata.len()-records.len(),"candidateRefutationRecords":records.len()},"records":records}),
    )
}
pub fn score(prepared: &Prepared, file: &Path, annotations: Option<&Path>) -> Result<Value> {
    let raw = io::text(&io::resolve(file)?, MAX_BYTES)?;
    let saved = schema("evalDecisions", &decoded(&raw)?)?;
    if saved["bundleDigest"] != prepared.digest {
        return Err("formalization_eval_decision_bundle_mismatch".into());
    }
    let bundle = &prepared.bundle;
    let cases = bundle["cases"]
        .as_array()
        .unwrap()
        .iter()
        .collect::<Vec<_>>();
    let metadata = cases
        .iter()
        .map(|&v| (text(&v["caseId"]), v))
        .collect::<HashMap<_, _>>();
    let mut decisions = HashMap::new();
    for d in saved["decisions"].as_array().unwrap() {
        let id = text(&d["caseId"]);
        if decisions.insert(id, d).is_some() {
            return Err("formalization_eval_decision_duplicate".into());
        }
        let m = metadata
            .get(id)
            .ok_or("formalization_eval_decision_case_unknown")?;
        if d["inputDigest"] != m["inputDigest"] {
            return Err("formalization_eval_decision_input_mismatch".into());
        }
        if let Some(compilation) = d.get("compilation") {
            let input = &prepared.inputs[id];
            let header = text(&input["header"]);
            let sep = if header.is_empty() || header.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            if compilation["sourceSha256"]
                != hash(&format!("{header}{sep}{}", text(&input["candidate"])))
            {
                return Err("formalization_eval_compilation_source_mismatch".into());
            }
        }
    }
    let measure_split = |which: &str| {
        metrics(
            &cases
                .iter()
                .copied()
                .filter(|v| v["split"] == which)
                .collect::<Vec<_>>(),
            &decisions,
        )
    };
    let test = measure_split("test");
    let mut overall = json!({"use":"descriptive-only-includes-validation-not-a-held-out-result"});
    overall
        .as_object_mut()
        .unwrap()
        .extend(metrics(&cases, &decisions).as_object().unwrap().clone());
    let (measurement, interpretation) = match text(&saved["origin"]["kind"]) {
        "preset" => ("preset", "preset-verdict-fixture-not-model-accuracy"),
        "model" => ("recorded-model", "saved-model-review-decisions"),
        _ => ("recorded-human", "saved-human-review-decisions"),
    };
    let mut report = json!({"schema":"theorem-os.formalization-evaluation-score.v1","modelInvoked":false,"bundleDigest":prepared.digest,"sourceSha256":bundle["sourceSha256"],
    "decisionsSha256":hash(&raw),"provenance":bundle["provenance"],"splitConfiguration":bundle["splitConfiguration"],"decisionOrigin":saved["origin"],
    "decisionEvidence":"saved-records-not-replayed","compilationEvidence":"saved-host-observations-not-replayed","measurementType":measurement,
    "measurement":{"target":"upstream-label-agreement","interpretation":"Scores compare saved review verdicts with unchanged supplied labels. Unknown and missing decisions remain in the full-case denominator. Label agreement does not certify semantic truth, measure candidate-generation accuracy, or accept a proof of the original theorem."},
    "semanticTruthCertified":false,"generationAccuracyMeasured":false,"originalTheoremProofAcceptanceMeasured":false,"decisionInvocationVerified":false,
    "interpretation":interpretation,"modelAccuracyMeasuredByThisCommand":false,"sourceIsSynthetic":bundle["provenance"]["kind"]=="synthetic-fixture",
    "toolchain":{"source":bundle["provenance"]["sourceToolchain"],"runtimeDefault":crate::lean_task::current_environment("standard").unwrap()["toolchain"],
    "note":"Compilation observations keep their recorded toolchain. A version change does not rewrite the semantic labels."},
    "splits":{"validation":measure_split("validation"),"test":test},"heldOut":{"split":"test","validationIncluded":false,"metrics":test},"overall":overall});
    if let Some(path) = annotations {
        report["candidateTruthEvidence"] = adjudications(prepared, path, &metadata)?
    }
    Ok(report)
}
