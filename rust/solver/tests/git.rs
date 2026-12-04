use std::{collections::HashMap, fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};
use theoremos_solver::git;

async fn invoke(
    repo: &Path,
    env: &HashMap<String, String>,
    args: &[&str],
    input: &[u8],
    quota: usize,
    ms: u64,
) -> git::Output {
    git::run(
        repo.to_str().unwrap(),
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        env,
        input,
        quota,
        Duration::from_millis(ms),
    )
    .await
}

#[tokio::test(flavor = "current_thread")]
async fn round_trips_binary_git_objects_and_checks_out_the_saved_commit() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let env = HashMap::from([
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), root.display().to_string()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ]);
    let run = async |args: &[&str], input: &[u8]| {
        let result = invoke(root, &env, args, input, 512 * 1024, 5000).await;
        assert!(
            result.error.is_none() && result.status.unwrap().success(),
            "{:?} {:?}",
            result.error,
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    run(&["init", "--quiet"], &[]).await;
    let source = (0..=255u8).cycle().take(256 * 1024).collect::<Vec<_>>();
    let id = run(&["hash-object", "-w", "--stdin"], &source).await;
    let id = std::str::from_utf8(&id).unwrap().trim();
    assert_eq!(run(&["cat-file", "blob", id], &[]).await, source);
    let missing = invoke(root, &env, &["show", "HEAD:missing"], &[], 1024, 5000).await;
    assert_eq!(missing.status.unwrap().code(), Some(128));
    assert!(missing.error.is_none() && !missing.stderr.is_empty());
    fs::write(root.join("source"), &source).unwrap();
    run(&["add", "--", "source"], &[]).await;
    run(
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@localhost",
            "commit",
            "--no-gpg-sign",
            "-qm",
            "fixture",
        ],
        &[],
    )
    .await;
    let checkout = root.join("checkout");
    run(
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            checkout.to_str().unwrap(),
            "HEAD",
        ],
        &[],
    )
    .await;
    assert_eq!(fs::read(checkout.join("source")).unwrap(), source);
    run(
        &["worktree", "remove", "--force", checkout.to_str().unwrap()],
        &[],
    )
    .await;
    assert!(!checkout.exists());
    let overflow = invoke(root, &env, &["cat-file", "blob", id], &[], 64000, 5000).await;
    assert_eq!(overflow.error.unwrap().raw_os_error(), Some(libc::ENOBUFS));
    assert_eq!(overflow.stdout.len(), 64000);
}

#[tokio::test(flavor = "current_thread")]
async fn deadline_stops_git_and_its_filter_before_it_can_write() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let env = HashMap::from([("PATH".into(), root.display().to_string())]);
    let missing = invoke(root, &env, &["status"], &[], 1024, 100).await;
    assert_eq!(missing.error.unwrap().raw_os_error(), Some(libc::ENOENT));
    let executable = root.join("git");
    fs::write(&executable, "#!/bin/sh\ncd \"$2\" || exit 1\n( trap '' TERM; /bin/sleep 0.3; /usr/bin/touch leaked ) &\nwait\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let stopped = invoke(root, &env, &["status"], &[], 1024, 100).await;
    assert_eq!(
        stopped.error.as_ref().unwrap().raw_os_error(),
        Some(libc::ETIMEDOUT)
    );
    assert_eq!(stopped.signal(), Some(libc::SIGTERM));
    tokio::time::sleep(Duration::from_millis(320)).await;
    assert!(!root.join("leaked").exists());
}
