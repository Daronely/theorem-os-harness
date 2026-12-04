//! Workbench release identity and capability reports.
use super::{App, ErrBox, Resp, identity, json};
use chrono::{SecondsFormat, Utc};
use serde_json::Value;
use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt, path::Path};

fn hex(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn frontend(root: &Path) -> Option<Value> {
    let build = identity::record(&root.join("build-info.json")).ok()??;
    let built_at = build["builtAt"].as_str()?;
    let digest = build["digest"].as_str()?;
    if build["schema"] != "theorem-os.web-build.v1"
        || chrono::DateTime::parse_from_rfc3339(built_at).is_err()
        || digest.len() != 64
        || !hex(digest)
    {
        return None;
    }
    let mut result = json!({"schema":build["schema"],"builtAt":built_at,"digest":digest});
    if let Some(commit) = build["commit"]
        .as_str()
        .filter(|s| (7..=40).contains(&s.len()) && hex(s))
    {
        result["commit"] = commit.into();
    }
    if build["modified"] == true {
        result["modified"] = true.into();
    }
    Some(result)
}

pub(super) fn disk(data: &Path) -> Option<(u64, u64)> {
    let Ok(path) = CString::new(data.as_os_str().as_bytes()) else {
        return None;
    };
    let mut stats = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: path is a live NUL-terminated string and stats is writable storage.
    if unsafe {
        libc::access(path.as_ptr(), libc::W_OK) != 0
            || libc::statfs(path.as_ptr(), stats.as_mut_ptr()) != 0
    } {
        return None;
    }
    // SAFETY: statfs succeeded and initialized the result.
    let stats = unsafe { stats.assume_init() };
    let block_size = u64::try_from(stats.f_bsize).ok()?;
    Some((
        stats.f_bavail.checked_mul(block_size)?,
        stats.f_blocks.checked_mul(block_size)?,
    ))
}

pub fn set_maintenance(data: &Path, body: &Value) -> Result<Value, super::ReadError> {
    let enabled = body["enabled"]
        .as_bool()
        .ok_or(super::ReadError::Http(400, "请选择是否暂停接单。"))?;
    crate::record_file::write_record(
        &data.join("operations/maintenance.json"),
        &json!({
            "enabled":enabled,
            "updatedAt":Utc::now().to_rfc3339_opts(SecondsFormat::Millis,true),
        }),
    )?;
    Ok(json!({"maintenance":enabled}))
}

impl App {
    pub(super) async fn product_status(&self, readyz: bool) -> Result<Resp, ErrBox> {
        let active = self.upstream.is_some();
        let (maintenance, writable, runtime_ready) = if active {
            let maintenance = identity::record(&self.data.join("operations/maintenance.json"))
                .map_err(|e| std::io::Error::other(format!("{e:?}")))?
                .is_some_and(|record| record["enabled"] == true);
            let runtime = self.readiness.probe(&self.worker_image).await;
            (
                maintenance,
                disk(&self.data).is_some_and(|(available, _)| available >= 1024u64.pow(3)),
                runtime["ready"] == true && runtime["nativeTeam"] == true,
            )
        } else {
            (false, false, false)
        };
        if readyz {
            let ready = !maintenance && writable && runtime_ready;
            let mut state =
                json!({"ready":ready,"maintenance":maintenance,"nativeTeam":runtime_ready});
            if let Some(commit) = &self.commit {
                state["commit"] = json!(commit);
            }
            return Ok(json(if ready { 200 } else { 503 }, state));
        }
        let mut release = json!({});
        if let Some(commit) = &self.commit {
            release["commit"] = json!(commit);
        }
        if let Some(build) = &self.frontend_build {
            release["frontend"] = build.clone();
        }
        Ok(json(
            200,
            json!({
                "checkedAt": Utc::now().to_rfc3339_opts(SecondsFormat::Millis,true),
                "release":release,
                "service":{"reachable":true,"maintenance":maintenance,"writable":writable,"runtimeReady":runtime_ready}
            }),
        ))
    }
}
