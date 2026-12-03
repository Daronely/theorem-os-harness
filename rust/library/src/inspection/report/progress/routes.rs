use super::*;

pub(super) struct Evidence<'a> {
    nodes: HashMap<&'a str, &'a Value>,
    versions: HashMap<&'a str, String>,
    environment: &'a Value,
    statuses: HashMap<String, &'static str>,
}
impl<'a> Evidence<'a> {
    pub(super) fn new(tasks: &'a [Value], environment: &'a Value) -> Self {
        Self {
            nodes: nodes(tasks),
            versions: versions(tasks),
            environment,
            statuses: HashMap::new(),
        }
    }
    fn status_inner(&mut self, id: &str) -> &'static str {
        let Some(&n) = self.nodes.get(id) else {
            return "none";
        };
        let t = &n["task"];
        let p = proof(n);
        if p.is_null() {
            return "none";
        }
        let v = &p["verification"];
        let refs = &p["references"];
        let proj = &p["projection"];
        let env = proj
            .get("environmentDigest")
            .unwrap_or(&refs["environmentDigest"]);
        if self
            .versions
            .get(id)
            .is_none_or(|version| p["taskDigest"] != *version)
            || nonempty(self.environment) && nonempty(env) && *env != *self.environment
        {
            return "stale";
        }
        let receipts = rows(&v["results"]);
        let valid_receipts = v["status"] == "kernel_verified"
            && nonempty(&v["targetCommit"])
            && !receipts.is_empty()
            && receipts.iter().all(|r| {
                r["status"] == "kernel_verified"
                    && r["targetCommit"] == v["targetCommit"]
                    && nonempty(&r["receiptId"])
                    && [
                        ("proofPath", t.get("proofPath")),
                        ("theoremName", t.get("theoremName")),
                        ("statementHash", p.get("taskDigest")),
                        ("leanStatementHash", p.get("taskDigest")),
                    ]
                    .iter()
                    .all(|(k, value)| r.get(k).is_none() || r.get(k) == *value)
            });
        let valid_inputs = |v: &Value| {
            v.is_array()
                && rows(v)
                    .iter()
                    .all(|r| r["taskId"].is_string() && r["taskDigest"].is_string())
        };
        let valid_refs = refs.is_null()
            || refs["scope"] != "statement"
                && refs["root"].get("file") == t.get("proofPath")
                && name_matches(&refs["root"]["name"], &t["theoremName"])
                && refs.get("tasks").is_none_or(valid_inputs);
        let valid_proj = proj.is_null()
            || ["environmentDigest", "problemReceiptDigest", "sourceDigest"]
                .iter()
                .all(|k| nonempty(&proj[k]))
                && (refs.is_null() || refs["environmentDigest"] == proj["environmentDigest"]);
        let conditions = rows(&p["conditions"]);
        let valid_conditions = p.get("conditions").is_none_or(|items| {
            valid_inputs(items)
                && conditions
                    .iter()
                    .map(|r| s(&r["taskId"]))
                    .collect::<HashSet<_>>()
                    .len()
                    == conditions.len()
        });
        if p["passed"] != true
            || !valid_receipts
            || !valid_refs
            || !valid_proj
            || !valid_conditions
            || nonempty(self.environment) && !nonempty(env)
        {
            return "unverified";
        }
        let inputs = rows(&refs["tasks"]);
        if conditions.iter().chain(inputs).any(|r| {
            self.versions
                .get(s(&r["taskId"]))
                .is_none_or(|version| r["taskDigest"] != *version)
        }) {
            return "stale";
        }
        if !conditions.is_empty() {
            return "conditional";
        }
        if nonempty(self.environment) && refs.is_null()
            || !rows(&t["dependsOn"]).is_empty() && !refs["tasks"].is_array()
        {
            return "unverified";
        }
        let statuses: Vec<_> = inputs
            .iter()
            .map(|r| self.status(s(&r["taskId"])))
            .collect();
        if statuses.contains(&"stale") {
            "stale"
        } else if statuses.iter().all(|s| *s == "checked") {
            "checked"
        } else {
            "unverified"
        }
    }
    pub(super) fn status(&mut self, id: &str) -> &'static str {
        if let Some(&status) = self.statuses.get(id) {
            return status;
        }
        self.statuses.insert(id.to_owned(), "unverified");
        let status = self.status_inner(id);
        self.statuses.insert(id.to_owned(), status);
        status
    }
    pub(super) fn settled(&mut self, id: &str, forbidden: Option<&str>) -> bool {
        let mut pending = vec![id];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if Some(id) == forbidden {
                return false;
            }
            if !seen.insert(id) {
                continue;
            }
            let Some(&n) = self.nodes.get(id) else {
                return false;
            };
            if n["status"] != "integrated"
                || !n["integratedCheck"].is_object()
                || self.status(id) != "checked"
            {
                return false;
            }
            pending.extend(
                rows(&n["integratedCheck"]["references"]["tasks"])
                    .iter()
                    .map(|r| s(&r["taskId"])),
            );
        }
        true
    }
    pub(super) fn describe(&mut self, routes: &[Value], tasks: &[Value]) -> Value {
        let definitions: Vec<_> = tasks.iter().map(|n| n["task"].clone()).collect();
        let mut reports = vec![];
        for r in routes {
            let target = s(&r["targetTaskId"]);
            let closing = s(&r["closingTaskId"]);
            let inputs = rows(&r["prerequisiteTaskIds"]);
            let valid = theoremos_solver::plan::recorded_route_valid(r, &definitions);
            let ready = valid
                && std::iter::once(closing)
                    .chain(inputs.iter().map(s))
                    .all(|id| self.settled(id, Some(target)));
            let close = self.nodes.get(closing).copied().unwrap_or(&Value::Null);
            let target_record = self.nodes.get(target).copied().unwrap_or(&Value::Null);
            let refs = &target_record["integratedCheck"]["references"];
            let connected = ready
                && self.settled(target, None)
                && rows(&refs["tasks"])
                    .iter()
                    .any(|r| r["taskId"] == closing && r["taskDigest"] == self.versions[closing])
                && rows(&refs["proof"]).iter().any(|r| {
                    r["file"] == close["task"]["proofPath"]
                        && name_matches(&r["name"], &close["task"]["theoremName"])
                });
            let mut ids = vec![];
            for id in inputs.iter().map(s).chain([closing, target]) {
                if !ids.contains(&id) {
                    ids.push(id)
                }
            }
            let missing: Vec<_> = ids
                .into_iter()
                .filter(|id| {
                    self.nodes.get(id).is_none_or(|n| {
                        let refs = &proof(n)["references"];
                        !refs["proof"].is_array() || !refs["tasks"].is_array()
                    })
                })
                .collect();
            let statuses: Vec<_> = inputs
                .iter()
                .map(|id| json!({"taskId":id,"status":self.status(s(id))}))
                .collect();
            let remaining: Vec<_> = inputs
                .iter()
                .filter(|id| !self.settled(s(id), Some(target)))
                .collect();
            reports.push(json!({
                "evidence": "recorded-not-replayed",
                "routeId": r["id"],
                "targetTaskId": target,
                "prerequisiteTaskIds": inputs,
                "closingTaskId": closing,
                "closingType": close["task"]["type"],
                "prerequisiteStatuses": statuses,
                "remainingPrerequisiteTaskIds": remaining,
                "closingStatus": self.status(closing),
                "ready": ready,
                "targetStatus": self.status(target),
                "connection": if connected{"closed-by-original-check"}else{"awaiting-original-check"},
                "referenceCoverageMissing": missing,
            }));
        }
        json!({"evidence":"recorded-not-replayed","routes":reports})
    }
}
