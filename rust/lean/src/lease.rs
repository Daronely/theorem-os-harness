//! A live Unix socket holds the immutable dependency image while the compiler uses it.
use serde_json::{Value, json};
use std::{os::unix::net::UnixStream as HeldLease, path::Path};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

pub async fn acquire(path: &Path, token: &str) -> Result<HeldLease, String> {
    let mut stream = UnixStream::connect(path).await.map_err(|e| e.to_string())?;
    let request = format!("{}\n", json!({"token":token}));
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut reply = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let n = stream.read(&mut chunk).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Proof environment lease closed before acknowledgement.".into());
        }
        reply.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&reply);
        if text.encode_utf16().count() > 1024 {
            return Err("Invalid proof environment lease acknowledgement.".into());
        }
        if let Some((line, _)) = text.split_once('\n') {
            let value: Value = serde_json::from_str(line)
                .map_err(|_| "Invalid proof environment lease acknowledgement.")?;
            if value["ok"] != true {
                return Err("Proof environment lease was rejected.".into());
            }
            return stream.into_std().map_err(|e| e.to_string());
        }
    }
}
