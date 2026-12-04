#![cfg(target_os = "linux")]

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::MetadataExt, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    process::{Child, Command},
    time::{sleep, timeout},
};

async fn start(scratch: &Path, args: &[&str]) -> (Child, Value) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_theorem-os"))
        .arg("__sealed-environment")
        .arg("--scratch-dir")
        .arg(scratch)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .await
        .unwrap();
    let reply = serde_json::from_str(&line).expect("custodian must publish a JSON response");
    (child, reply)
}

#[tokio::test]
#[ignore = "requires Linux FUSE, squashfuse or snapfuse, and mksquashfs"]
async fn exports_and_reopens_an_image_and_keeps_it_mounted_for_a_reader() {
    timeout(Duration::from_secs(30), async {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("package");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("Fixture.lean"), b"-- published\n").unwrap();
        let scratch = temp.path().join("scratch");
        fs::create_dir(&scratch).unwrap();
        let image = temp.path().join("cache.squashfs");
        let (mut builder, publication) = start(
            &scratch,
            &[
                "--source",
                source.to_str().unwrap(),
                "--export-image",
                image.to_str().unwrap(),
            ],
        )
        .await;
        assert_eq!(publication["state"], "ready", "{publication}");
        let bytes = fs::read(&image).unwrap();
        let digest = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(publication["imageSha256"], digest);
        assert_eq!(publication["imageBytes"], bytes.len() as u64);
        assert_eq!(fs::metadata(&image).unwrap().mode() & 0o777, 0o400);
        drop(builder.stdin.take());
        assert!(builder.wait().await.unwrap().success());
        fs::remove_dir_all(&source).unwrap();

        let (mut rejected, error) = start(
            &scratch,
            &[
                "--image",
                image.to_str().unwrap(),
                "--expected-image-sha256",
                &"0".repeat(64),
            ],
        )
        .await;
        assert_eq!(error["state"], "blocked", "{error}");
        assert!(error["error"].as_str().unwrap().contains("digest changed"));
        assert!(!rejected.wait().await.unwrap().success());

        let (mut holder, ready) = start(
            &scratch,
            &[
                "--image",
                image.to_str().unwrap(),
                "--expected-image-sha256",
                &digest,
            ],
        )
        .await;
        assert_eq!(ready["state"], "ready", "{ready}");
        let pid = holder.id().unwrap();
        assert_eq!(ready["pid"], pid);
        let image_fd = ready["imageFd"].as_u64().unwrap();
        let backing_file = fs::read_link(format!("/proc/{pid}/fd/{image_fd}")).unwrap();
        assert!(backing_file.starts_with(&scratch));
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
        let root = Path::new(ready["rootPath"].as_str().unwrap());
        let root_fd = ready["rootFd"].as_u64().unwrap();
        assert_eq!(root, Path::new(&format!("/proc/{pid}/fd/{root_fd}")));
        let metadata = fs::metadata(root).unwrap();
        assert_eq!(ready["device"], metadata.dev());
        assert_eq!(ready["inode"], metadata.ino());
        assert_eq!(ready["imageSha256"], digest);

        let socket = ready["leaseSocket"].as_str().unwrap();
        let mut lease = UnixStream::connect(socket).await.unwrap();
        let request = json!({"token": ready["leaseToken"], "action": "acquire"});
        lease
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        let mut ack = String::new();
        BufReader::new(&mut lease)
            .read_line(&mut ack)
            .await
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&ack).unwrap()["ok"], true);
        drop(holder.stdin.take());
        // Wait for the holder to observe EOF and stop accepting new readers.
        while UnixStream::connect(socket).await.is_ok() {
            sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            fs::read(root.join("Fixture.lean")).unwrap(),
            b"-- published\n"
        );
        assert!(holder.try_wait().unwrap().is_none());
        drop(lease);
        assert!(holder.wait().await.unwrap().success());
        assert!(!root.exists());
    })
    .await
    .expect("image publication or lease release did not finish");
}
