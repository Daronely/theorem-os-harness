//! Select a challenge's pack in publication order. A later record may depend on an earlier selection.
use super::{Result, s};
use crate::{
    author::pack::{self, Pack, Source},
    catalog::{self, hash},
    host_release::{self, Target},
    knowledge::archive::arr,
    packing,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::{
    configuration::canonical_library_json,
    declarations::{self, Mode},
};

pub(super) struct Host<'a> {
    pub config: &'a Path,
    pub workspace: &'a Path,
    pub challenge_id: &'a str,
    pub version: &'a str,
    pub environment: &'a str,
}

impl Host<'_> {
    pub(super) fn lake_manifest(&self) -> String {
        let resource = match self.environment {
            "mathlib" => include_str!("../../../../resources/mathlib/environment.json"),
            "mathlib-4.8" => include_str!("../../../../resources/mathlib/environment-4.8.json"),
            "standard" => return json!({"version":"1.1.0","packagesDir":".lake/packages","packages":[],"name":"theorem_os_problem","lakeDir":".lake"}).to_string(),
            _ => include_str!("../../../../resources/openai-math/environment.json"),
        };
        serde_json::from_str::<Value>(resource).unwrap()["manifest"].to_string()
    }
}

pub(super) struct Selection {
    pub pack: Option<Pack>,
    pub included: Vec<String>,
    pub skipped: Vec<Value>,
    pub binding: Option<Value>,
    provenance: Vec<String>,
}
pub(super) struct Authority<'a> {
    pub config: &'a Path,
    pub workspace: &'a Path,
    pub binding: &'a Value,
}

fn reason(
    record: &Value,
    installed: &HashMap<String, String>,
    challenge: &HashSet<String>,
    environment: &str,
    authority: Option<&Authority<'_>>,
) -> Result<Option<&'static str>> {
    if let Some(authority) = authority {
        let contents = canonical_library_json(record);
        if record["provenance"]["binding"] != *authority.binding
            || !host_release::registry::evidence(
                authority.config,
                authority.workspace,
                "records",
                &hash(&contents),
                &contents,
                false,
            )?
        {
            return Ok(Some("provenance"));
        }
    }
    let changed = |item: &Value| {
        installed.get(s(&item["file"])).map(String::as_str) != Some(s(&item["digest"]))
    };
    if arr(&record["provenance"]["visible"]).iter().any(changed) {
        return Ok(Some("visibility"));
    }
    let source = s(&record["source"]);
    if authority.is_some() {
        let modules = installed
            .keys()
            .map(|file| pack::import_name(file))
            .collect();
        let regions = declarations::scan(source, Mode::Named);
        let names = declarations::qualified_names(source, &regions);
        let theorems = regions
            .iter()
            .zip(names)
            .filter(|(r, _)| r.kind == "theorem")
            .map(|(_, name)| name)
            .collect::<Vec<_>>();
        if !host_release::auto_source::inspect(s(&record["name"]), source, &modules, false)
            .is_empty()
            || json!(theorems) != record["theorems"]
        {
            return Ok(Some("source"));
        }
    }
    Ok(if record["environment"]["digest"] != environment {
        Some("environment")
    } else if installed.contains_key(s(&record["file"])) {
        Some("file_present")
    } else if arr(&record["requires"]).iter().any(changed) {
        Some("requirement_missing")
    } else if arr(&record["visible"])
        .iter()
        .any(|f| !installed.contains_key(s(f)))
    {
        Some("visibility")
    } else if declarations::qualified_names(source, &declarations::scan(source, Mode::Named))
        .iter()
        .any(|n| challenge.contains(n))
    {
        Some("declaration_conflict")
    } else {
        None
    })
}

pub(super) fn select(
    records: &[Value],
    base: Option<Pack>,
    source: &str,
    environment: &str,
    host: Option<Host<'_>>,
) -> Result<Selection> {
    let toolchain = host
        .as_ref()
        .map(|h| format!("leanprover/lean4:v{}", h.version))
        .unwrap_or_default();
    let manifest = host.as_ref().map(Host::lake_manifest).unwrap_or_default();
    let target = || Target {
        toolchain: &toolchain,
        lake_manifest: manifest.as_bytes(),
        runtime_digest: environment,
    };
    let effective = host
        .as_ref()
        .map(|host| {
            host_release::resolve_host(
                host.config,
                host.workspace,
                host.challenge_id,
                None,
                target(),
            )
        })
        .transpose()?;
    let authority = host
        .as_ref()
        .zip(effective.as_ref())
        .map(|(host, effective)| Authority {
            config: host.config,
            workspace: host.workspace,
            binding: &effective["binding"],
        });
    let base = match &effective {
        Some(effective) => {
            serde_json::from_value(effective["pack"].clone()).map_err(|e| e.to_string())?
        }
        None => base,
    };
    let mut selection = select_records(records, base, source, environment, authority)?;
    let binding = if let (Some(host), Some(effective)) = (host.as_ref(), effective.as_ref()) {
        let statement = crate::trim(source);
        if statement.is_empty() {
            return Err("Mathematics problemContract.formalStatement is required".into());
        }
        let payload = json!({"schema":"deepscientist.mathematics.lean-statement.v1","statement":statement,"assumptions":[]});
        let task = format!("lean-task-{}", &hash(&payload.to_string())[..16]);
        let entry = json!({"schema":"theorem-os.auto-library-authorization.v1","taskId":task,"workspace":host.workspace,"parent":{"taskId":host.challenge_id},"parentBinding":effective["binding"],"pack":selection.pack,"provenanceSha256":hash(&catalog::canonical(json!(selection.provenance)))});
        host_release::authorize_task(
            host.config,
            host.workspace,
            target(),
            &canonical_library_json(&entry),
        )?;
        Some(host_release::resolve_host(host.config,host.workspace,&task,None,target())?["binding"].clone())
    } else {
        None
    };
    selection.binding = binding;
    Ok(selection)
}

/// Select against a previously authenticated parent. Build recovery must never authorize a child.
pub(super) fn select_records(
    records: &[Value],
    base: Option<Pack>,
    source: &str,
    environment: &str,
    authority: Option<Authority<'_>>,
) -> Result<Selection> {
    if authority
        .as_ref()
        .is_some_and(|a| a.binding["runtimeEnvironmentDigest"] != environment)
    {
        return Err("auto_library_environment_changed".into());
    }
    let mut installed = base
        .iter()
        .flat_map(|p| p.modules.iter())
        .map(|m| (m.file.clone(), hash(&m.source)))
        .collect::<HashMap<_, _>>();
    let challenge = declarations::qualified_names(source, &declarations::scan(source, Mode::Named))
        .into_iter()
        .collect();
    let mut included = Vec::new();
    let mut skipped = Vec::new();
    let mut modules = Vec::<Source>::new();
    let mut provenance = Vec::new();
    for record in records {
        if let Some(reason) = reason(
            record,
            &installed,
            &challenge,
            environment,
            authority.as_ref(),
        )? {
            skipped.push(json!({"name":record["name"],"reason":reason}));
            continue;
        }
        let prover = &record["prover"];
        let mut origin = json!({"kind":"run","file":"Submission.lean","runId":prover["runId"],"commit":prover["commit"]});
        for key in ["receiptDigest", "environmentDigest"] {
            if let Some(v) = prover.get(key) {
                origin[key] = v.clone();
            }
        }
        if !arr(&prover["dropped"]).is_empty() {
            origin["dropped"] = prover["dropped"].clone();
        }
        let file = s(&record["file"]).to_owned();
        installed.insert(file.clone(), s(&record["sourceDigest"]).to_owned());
        modules.push(Source {
            file,
            source: s(&record["source"]).to_owned(),
            origin: serde_json::from_value(origin).map_err(|e| e.to_string())?,
        });
        included.push(s(&record["name"]).to_owned());
        if authority.is_some() {
            provenance.push(hash(&canonical_library_json(record)));
        }
    }
    let pack = if modules.is_empty() {
        base
    } else {
        Some(packing::merge(base.into_iter().chain([Pack {
            schema: pack::SCHEMA.into(),
            modules,
            requires: None,
        }]))?)
    };
    Ok(Selection {
        pack,
        included,
        skipped,
        provenance,
        binding: None,
    })
}
