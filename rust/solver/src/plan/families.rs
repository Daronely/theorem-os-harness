use super::*;

fn member_index<'a>(family: &str, id: &'a str) -> Option<&'a str> {
    let index = id.strip_prefix(family)?.strip_prefix("_c")?;
    (!index.is_empty()
        && (index == "0" || !index.starts_with('0'))
        && index.bytes().all(|b| b.is_ascii_digit()))
    .then_some(index)
}
pub(super) fn parent<'a>(tasks: &'a [Value], id: &str) -> Option<&'a Value> {
    tasks.iter().find(|t| {
        let f = &t["family"];
        member_index(s(&t["id"]), id)
            .and_then(|i| i.parse::<u64>().ok())
            .is_some_and(
                |i| match (count(&f["hi"]), count(&f["lo"]), count(&f["chunk"])) {
                    (Some(hi), Some(lo), Some(chunk)) if hi > lo && chunk > 0 => {
                        i < (hi - lo).div_ceil(chunk)
                    }
                    _ => false,
                },
            )
    })
}
fn family_field(t: &Value) -> Option<&'static str> {
    let f = &t["family"];
    if !keys_only(f, &["lo", "hi", "chunk", "predicate"]) {
        return Some("family");
    }
    let (Some(lo), Some(hi)) = (count(&f["lo"]), count(&f["hi"])) else {
        return Some("family.range");
    };
    if lo >= hi {
        return Some("family.range");
    }
    if !count(&f["chunk"]).is_some_and(|n| n > 0 && (hi - lo).div_ceil(n) <= 256) {
        return Some("family.chunk");
    }
    if !lean_name(&f["predicate"]) || s(&f["predicate"]).split('.').next() == Some("i") {
        return Some("family.predicate");
    }
    if t["kind"] != "lemma" || has(t, "declaration") {
        return Some("kind");
    }
    if !t["id"].is_string() || len(s(&t["id"])) + 5 > 64 {
        return Some("id");
    }
    None
}
pub(super) fn expand(tasks: Vec<Value>) -> Result<Vec<Value>> {
    let parents = tasks
        .iter()
        .filter(|t| t.is_object() && has(t, "family"))
        .collect::<Vec<_>>();
    for parent in &parents {
        if let Some(field) = family_field(parent) {
            let hint = match field {
                "kind" => "Only a kind:\"lemma\" proposition task may declare a family.",
                "id" => "Use a family id of at most 59 characters.",
                _ => {
                    "A family is {\"lo\":0,\"hi\":N,\"chunk\":K,\"predicate\":\"Namespace.name\"} with lo < hi, at most 256 members and a predicate naming a declaration other than the binder i."
                }
            };
            return Err(problem_error(
                "math_plan_invalid_task",
                json!({"taskId":parent["id"].as_str(),"field":field}),
                hint,
            ));
        }
    }
    let parent_ids = parents
        .into_iter()
        .map(|t| s(&t["id"]).to_owned())
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for mut t in tasks {
        if has(&t, "familyMember") {
            continue;
        }
        if let Some(id) = parent_ids
            .iter()
            .find(|id| member_index(id, s(&t["id"])).is_some())
        {
            return Err(problem_error(
                "math_plan_family_member_edited",
                json!({"taskId":t["id"],"familyId":id}),
                &format!(
                    "Ids {id}_c0, {id}_c1, … are reserved for the members of family task {id}; change the family task instead of a member, or use another id."
                ),
            ));
        }
        if !has(&t, "family") {
            out.push(t);
            continue;
        }
        let id = s(&t["id"]).to_owned();
        let f = &t["family"];
        let lo = count(&f["lo"]).unwrap();
        let hi = count(&f["hi"]).unwrap();
        let chunk = count(&f["chunk"]).unwrap();
        let pred = s(&f["predicate"]).to_owned();
        let ty = |lo, hi| format!("∀ i : Nat, {lo} ≤ i → i < {hi} → {pred} i");
        let valid = !has(&t, "dependsOn") || t["dependsOn"].is_array();
        let inputs = list(&t["dependsOn"])
            .iter()
            .filter(|v| member_index(&id, s(v)).is_none())
            .cloned()
            .collect::<Vec<_>>();
        let mut members = Vec::new();
        if let Some(name) = t["theoremName"].as_str() {
            for i in 0..(hi - lo).div_ceil(chunk) {
                let start = lo + i * chunk;
                let end = hi.min(start + chunk);
                let mut member = json!({"id":format!("{id}_c{i}"),"kind":"lemma","objective":format!("Member {i} of family {id}: prove {pred} i for {start} ≤ i < {end}. The host assembles the family from its members; see the family task for the route."),"theoremName":format!("{name}_c{i}"),"type":ty(start,end),"dependsOn":inputs,"familyMember":id});
                extend(
                    &mut member,
                    pick(&t, &["proofPath", "groupId", "sharing", "status"]),
                );
                members.push(member)
            }
        }
        if valid {
            t["dependsOn"] = inputs
                .into_iter()
                .chain(members.iter().map(|m| m["id"].clone()))
                .collect::<Vec<_>>()
                .into()
        }
        t["type"] = ty(lo, hi).into();
        if !has(&t, "conditional") {
            t["conditional"] = true.into()
        }
        out.push(t);
        out.extend(members);
    }
    Ok(out)
}
