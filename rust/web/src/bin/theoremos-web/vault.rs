//! Key updates from the HTTP endpoint and run submissions share the identity writer.
use crate::{
    community::ReadError,
    identity::{digest, record},
    record_file::write_record,
};
use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Payload},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rand::{RngCore, rngs::OsRng};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io,
    path::Path,
};

fn cipher() -> Option<Aes256Gcm> {
    let key = std::env::var("THEOREMOS_WEB_KEY_SECRET").ok()?;
    let bytes = key.trim().as_bytes();
    if bytes.len() != 64 || !bytes.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let decoded: Vec<u8> = bytes
        .chunks_exact(2)
        .map(|s| u8::from_str_radix(std::str::from_utf8(s).unwrap(), 16).unwrap())
        .collect();
    Aes256Gcm::new_from_slice(&decoded).ok()
}
pub fn list(data: &Path, account: &str, providers: &[Value]) -> Result<Vec<Value>, ReadError> {
    let mut saved = Vec::new();
    let Some(record) = record(&data.join("keys").join(format!("{}.json", digest(account))))? else {
        return Ok(saved);
    };
    let Some(cipher) = cipher() else {
        return Ok(saved);
    };
    for provider in providers {
        let (Some(id), Some(url)) = (provider["id"].as_str(), provider["baseUrl"].as_str()) else {
            continue;
        };
        let seal = &record["providers"][id];
        if seal["baseUrl"] != url {
            continue;
        }
        let decode = |k: &str| STANDARD.decode(seal[k].as_str().unwrap_or("")).ok();
        let (Some(iv), Some(mut data), Some(tag)) = (decode("iv"), decode("data"), decode("tag"))
        else {
            continue;
        };
        if iv.len() != 12 || tag.len() != 16 {
            continue;
        }
        data.extend(tag);
        let aad = serde_json::to_vec(&["theorem-os.web-key.v1", account, id, url])?;
        if let Ok(bytes) = cipher.decrypt(
            iv.as_slice().into(),
            Payload {
                msg: &data,
                aad: &aad,
            },
        ) && let Ok(secret) = String::from_utf8(bytes)
            && !secret.is_empty()
        {
            let characters: Vec<_> = secret.encode_utf16().collect();
            saved.push(json!({"providerId":id,"ending":String::from_utf16_lossy(&characters[characters.len().saturating_sub(4)..])}));
        }
    }
    Ok(saved)
}
pub enum Change<'a> {
    Save {
        provider: &'a str,
        url: &'a str,
        key: &'a str,
    },
    Remove(&'a str),
    RemoveAccount,
}
pub fn change(root: &Path, id: &str, action: Change<'_>) -> Result<(), ReadError> {
    let path = root.join("keys").join(format!("{}.json", digest(id)));
    let remove = || match fs::remove_file(&path) {
        Ok(()) => Ok(File::open(path.parent().unwrap())?.sync_all()?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    };
    if matches!(action, Change::RemoveAccount) {
        return remove();
    }
    let mut state = record(&path)?.unwrap_or_else(|| json!({"providers":{}}));
    let providers = state["providers"]
        .as_object_mut()
        .ok_or_else(|| ReadError::Invalid("web_key_vault_invalid".into()))?;
    match action {
        Change::Save { provider, url, key } => {
            let cipher = cipher().ok_or(ReadError::Http(404, "当前服务未启用保存 Key。"))?;
            let mut iv = [0; 12];
            OsRng.fill_bytes(&mut iv);
            let aad = serde_json::to_vec(&["theorem-os.web-key.v1", id, provider, url])?;
            let bytes = cipher
                .encrypt(
                    (&iv).into(),
                    Payload {
                        msg: key.as_bytes(),
                        aad: &aad,
                    },
                )
                .map_err(|_| ReadError::Invalid("web_key_vault_seal_failed".into()))?;
            let (data, tag) = bytes.split_at(bytes.len() - 16);
            providers.insert(provider.into(),json!({"baseUrl":url,"iv":STANDARD.encode(iv),"tag":STANDARD.encode(tag),"data":STANDARD.encode(data)}));
        }
        Change::Remove(provider) => {
            if providers.remove(provider).is_none() {
                return Ok(());
            }
            if providers.is_empty() {
                return remove();
            }
        }
        Change::RemoveAccount => unreachable!(),
    }
    write_record(&path, &state)
}
