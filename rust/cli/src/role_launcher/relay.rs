use std::{io, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream, UnixListener, UnixStream},
    time::timeout,
};

const CONTROL_SOCKET: &str = "/control/native.sock";
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const FORBIDDEN: &[u8] =
    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

// A request EOF half-closes the upstream. An upstream EOF finishes the response,
// even if the client leaves its write side open while waiting for our close.
async fn forward<C, U>(client: C, upstream: U) -> io::Result<()>
where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let (mut upstream_read, mut upstream_write) = tokio::io::split(upstream);
    let upload = async {
        tokio::io::copy(&mut client_read, &mut upstream_write).await?;
        upstream_write.shutdown().await
    };
    let download = tokio::io::copy(&mut upstream_read, &mut client_write);
    tokio::pin!(download);
    tokio::select! {
        end = upload => { end?; download.await?; },
        end = &mut download => { end?; },
    }
    Ok(())
}

fn rewrite(head: &[u8], allowed: &[Vec<u8>]) -> Option<Vec<u8>> {
    let mut rest = head;
    let mut next_line = || {
        if rest.is_empty() {
            return None;
        }
        let end = rest
            .windows(2)
            .position(|s| s == b"\r\n")
            .unwrap_or(rest.len());
        let line = &rest[..end];
        rest = rest.get(end + 2..).unwrap_or_default();
        Some(line)
    };
    let request = next_line()?;
    if !allowed.iter().any(|line| line == request) {
        return None;
    }
    let mut result = request.to_vec();
    result.extend_from_slice(b"\r\n");
    while let Some(line) = next_line() {
        let field = line.split(|&b| b == b':').next().unwrap_or_default();
        if [b"host".as_slice(), b"connection", b"proxy-connection"]
            .iter()
            .any(|name| field.eq_ignore_ascii_case(name))
        {
            continue;
        }
        result.extend_from_slice(line);
        result.extend_from_slice(b"\r\n");
    }
    result.extend_from_slice(b"Host: formalization-relay.local\r\nConnection: close\r\n\r\n");
    Some(result)
}

async fn model(mut client: TcpStream, allowed: &[Vec<u8>]) -> io::Result<()> {
    let mut pending = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let n = timeout(IO_TIMEOUT, client.read(&mut chunk)).await??;
        if n == 0 || pending.len() + n > 65_536 {
            return Ok(());
        }
        let from = pending.len().saturating_sub(3);
        pending.extend_from_slice(&chunk[..n]);
        if let Some(i) = pending[from..].windows(4).position(|s| s == b"\r\n\r\n") {
            let end = from + i;
            let Some(headers) = rewrite(&pending[..end], allowed) else {
                timeout(IO_TIMEOUT, client.write_all(FORBIDDEN)).await??;
                return Ok(());
            };
            let mut upstream = UnixStream::connect("/run/model.sock").await?;
            upstream.write_all(&headers).await?;
            upstream.write_all(&pending[end + 4..]).await?;
            return forward(client, upstream).await;
        }
    }
}

pub(super) async fn start(routes: Vec<String>, control: Option<u16>) -> io::Result<()> {
    let http = TcpListener::bind(("127.0.0.1", 18888)).await?;
    if let Some(port) = control {
        let socket = UnixListener::bind(CONTROL_SOCKET)?;
        std::fs::set_permissions(CONTROL_SOCKET, std::fs::Permissions::from_mode(0o600))?;
        tokio::spawn(async move {
            while let Ok((client, _)) = socket.accept().await {
                tokio::spawn(async move {
                    if let Ok(Ok(upstream)) =
                        timeout(IO_TIMEOUT, TcpStream::connect(("127.0.0.1", port))).await
                    {
                        let _ = forward(client, upstream).await;
                    }
                });
            }
        });
    }
    let allowed: Arc<Vec<_>> = Arc::new(
        routes
            .iter()
            .map(|r| format!("POST {r} HTTP/1.1").into_bytes())
            .collect(),
    );
    tokio::spawn(async move {
        while let Ok((client, _)) = http.accept().await {
            let allowed = Arc::clone(&allowed);
            tokio::spawn(async move {
                let _ = model(client, &allowed).await;
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_authority_and_connection_on_the_exact_model_route() {
        let allowed = [b"POST /v1/responses HTTP/1.1".to_vec()];
        let head = b"POST /v1/responses HTTP/1.1\r\nhOsT: old\r\nAuthorization: token\r\nCoNnEcTiOn: keep-alive\r\nPrOxY-CoNnEcTiOn: keep-alive\r\nX-Bytes: \xff";
        assert_eq!(rewrite(head, &allowed).unwrap(), b"POST /v1/responses HTTP/1.1\r\nAuthorization: token\r\nX-Bytes: \xff\r\nHost: formalization-relay.local\r\nConnection: close\r\n\r\n");
        assert!(rewrite(b"GET /v1/responses HTTP/1.1", &allowed).is_none());
        assert!(rewrite(b"POST /v1/responses?q=1 HTTP/1.1", &allowed).is_none());
    }

    #[tokio::test]
    async fn request_eof_allows_the_final_response() {
        let (mut client, inbound) = tokio::io::duplex(128);
        let (mut server, outbound) = tokio::io::duplex(128);
        let relay = tokio::spawn(forward(inbound, outbound));
        client.write_all(b"data").await.unwrap();
        client.shutdown().await.unwrap();
        let mut bytes = Vec::new();
        server.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes, b"data");
        server.write_all(b"done").await.unwrap();
        server.shutdown().await.unwrap();
        bytes.clear();
        client.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes, b"done");
        relay.await.unwrap().unwrap();
    }
}
