//! Run the proof supervisor from the Rust service. The private socket carries the
//! prepared request and its evidence while input assembly still uses the compatibility host.
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream, unix::OwnedWriteHalf},
    process::Command,
    sync::watch,
    task::{JoinHandle, JoinSet},
};

pub(super) struct Dispatch {
    stop: watch::Sender<()>,
    listener: JoinHandle<io::Result<()>>,
}

impl Dispatch {
    pub(super) fn listen(
        socket: &Path,
        helper: PathBuf,
        image: String,
        native_only: bool,
    ) -> io::Result<Self> {
        let listener = UnixListener::bind(socket)?;
        let (stop, mut closing) = watch::channel(());
        let listener = tokio::spawn(async move {
            let mut running = JoinSet::new();
            let result = loop {
                tokio::select! {
                    biased;
                    _ = closing.changed() => break Ok(()),
                    _ = running.join_next(), if !running.is_empty() => {},
                    accepted = listener.accept() => {
                        let (stream, _) = match accepted {
                            Ok(pair) => pair,
                            Err(error) => break Err(error),
                        };
                        let (helper, image, closing) = (helper.clone(), image.clone(), closing.clone());
                        running.spawn(async move { serve(stream, &helper, &image, native_only, closing).await });
                    }
                }
            };
            drop(listener);
            while running.join_next().await.is_some() {}
            result
        });
        Ok(Self { stop, listener })
    }

    pub(super) async fn close(self) -> io::Result<()> {
        drop(self.stop);
        self.listener.await?
    }
}

async fn write_packet(output: &mut OwnedWriteHalf, packet: Value) {
    let mut bytes = packet.to_string().into_bytes();
    bytes.push(b'\n');
    let _ = output.write_all(&bytes).await;
}

async fn serve(
    stream: UnixStream,
    helper: &Path,
    image: &str,
    native_only: bool,
    mut closing: watch::Receiver<()>,
) {
    let (input, mut output) = stream.into_split();
    let mut input = BufReader::new(input);
    let mut raw = Vec::new();
    tokio::select! {
        biased;
        _ = closing.changed() => return,
        read = input.read_until(b'\n', &mut raw) => {
            if !matches!(read, Ok(n) if n > 0) || raw.last() != Some(&b'\n') {
                return;
            }
        }
    }
    let Ok(request) = serde_json::from_slice::<Value>(&raw) else {
        write_packet(
            &mut output,
            json!({"kind":"failure","message":"运行请求无效。"}),
        )
        .await;
        return;
    };
    drop(raw);
    let mut launch =
        serde_json::to_vec(&json!({"image":image,"request":request,"require_native":native_only}))
            .unwrap();
    launch.push(b'\n');

    // Only cancellation is sent after the request. A lost connection also stops
    // the worker so an abandoned dispatcher cannot hold a Docker container open.
    let cancel = async {
        let mut control = [0];
        tokio::select! {
            _ = closing.changed() => {},
            _ = input.read(&mut control) => {},
        }
    };
    match supervise(helper, launch, &mut output, cancel).await {
        Ok(status) => write_packet(&mut output, json!({"kind":"exit","code":status.code()})).await,
        Err(reason) => write_packet(&mut output, json!({"kind":"failure","message":reason})).await,
    }
}

async fn supervise(
    helper: &Path,
    launch: Vec<u8>,
    output: &mut OwnedWriteHalf,
    cancel: impl Future<Output = ()>,
) -> Result<ExitStatus, &'static str> {
    let mut child = Command::new(helper)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "无法启动 Rust 作业执行器。")?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();

    let mut cancel = std::pin::pin!(cancel);
    let sent = tokio::select! {
        biased;
        _ = &mut cancel => false,
        result = stdin.write_all(&launch) => result.is_ok(),
    };
    drop(launch);

    let transferred = if sent {
        let mut relay = std::pin::pin!(tokio::io::copy(&mut stdout, output));
        tokio::select! {
            result = &mut relay => result.is_ok(),
            _ = &mut cancel => {
                let _ = stdin.write_all(b"cancel\n").await;
                relay.await.is_ok()
            }
        }
    } else {
        false
    };
    if sent && !transferred {
        let _ = stdin.write_all(b"cancel\n").await;
    }
    // The helper also treats EOF as a stop, including before request startup.
    drop(stdin);
    if !transferred {
        let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
    }
    // The child has finished capture and Docker cleanup before we report its exit.
    child.wait().await.map_err(|_| "Rust 作业执行器意外退出。")
}
