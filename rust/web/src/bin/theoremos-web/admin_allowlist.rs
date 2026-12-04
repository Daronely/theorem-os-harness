//! Preserve the editable allowlist's original lines and revoke sessions when admission changes.
use super::{Auth, ReadError, Sessions, auth::normalize, challenges, record};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::Path,
};
use theoremos_lean::declarations::whitespace;

type Result<T> = std::result::Result<T, ReadError>;

pub(super) fn address(line: &str) -> String {
    line.split('#')
        .next()
        .unwrap_or_default()
        .trim_matches(whitespace)
        .to_lowercase()
}

fn lines(file: &Path) -> Result<Vec<String>> {
    let contents = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut lines: Vec<_> = contents.split('\n').map(str::to_owned).collect();
    while lines
        .last()
        .is_some_and(|s| s.trim_matches(whitespace).is_empty())
    {
        lines.pop();
    }
    Ok(lines)
}

fn replace(file: &Path, lines: &[String]) -> Result<()> {
    let dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    crate::record_file::ensure_directory(dir)?;
    let mut pending = tempfile::NamedTempFile::new_in(dir)?;
    for line in lines {
        writeln!(pending, "{line}")?;
    }
    pending.as_file().sync_all()?;
    pending.persist(file).map_err(|e| e.error)?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

impl Auth {
    pub(super) fn allowlist_entries(&self) -> Result<HashMap<String, &'static str>> {
        let mut result = HashMap::new();
        if let Some(file) = &self.allowlist_file {
            for email in lines(file)?
                .iter()
                .map(|s| address(s))
                .filter(|s| !s.is_empty())
            {
                result.insert(email, "file");
            }
        }
        for email in &self.allowlist {
            result.insert(email.clone(), "config");
        }
        for email in &self.admins {
            result.insert(email.clone(), "admin");
        }
        Ok(result)
    }
}

impl Sessions {
    pub(super) fn update_allowlist(
        &mut self,
        root: &Path,
        body: &Value,
        remove: bool,
    ) -> Result<()> {
        let email = normalize(&body["email"], true)?;
        let auth = self
            .settings
            .as_ref()
            .and_then(|s| s.auth.as_ref())
            .ok_or(ReadError::Http(403, "需要管理员账号。"))?;
        let file = auth.allowlist_file.as_deref().ok_or(ReadError::Http(
            409,
            "服务没有配置白名单文件，无法在线修改。",
        ))?;
        let mut contents = lines(file)?;
        let fixed = auth.admins.contains(&email) || auth.allowlist.contains(&email);
        let present = contents.iter().any(|line| address(line) == email);
        if !remove {
            if !fixed && !present {
                contents.push(email);
                replace(file, &contents)?;
            }
            return Ok(());
        }
        if fixed {
            return Err(ReadError::Http(
                409,
                "这个邮箱由服务配置加入，需要在部署配置中移除。",
            ));
        }
        if !present {
            return Err(ReadError::Http(404, "这个邮箱不在白名单中。"));
        }
        contents.retain(|line| address(line) != email);
        let admitted: HashSet<_> = contents.iter().map(|line| address(line)).collect();
        // File edits can also have removed other addresses. Check the resulting list before publishing it.
        let mut revoked = Vec::new();
        for session in self.active.values() {
            let Some(account) = &session.account else {
                continue;
            };
            let stored =
                record(&challenges::at(root, "accounts", account.login()))?.unwrap_or(Value::Null);
            let allowed = auth
                .configured_admission(account.login(), &stored)
                .unwrap_or_else(|| admitted.contains(account.login()));
            if !allowed {
                revoked.push(session.id.clone());
            }
        }
        // Keep the list editable on a failed removal. A retry must still find any session record left on disk.
        for id in &revoked {
            crate::session_http::remove(root, id)?;
        }
        let file = file.to_owned();
        for id in revoked {
            self.forget(&id);
        }
        replace(&file, &contents)?;
        self.challenges.invalidate(&email);
        Ok(())
    }
}
