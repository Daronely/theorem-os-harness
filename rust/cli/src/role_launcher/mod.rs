//! Run the language-role command behind the namespace's private loopback relay.
mod relay;

use std::{env, fs, io, os::unix::process::ExitStatusExt, process::Stdio};
use tokio::{
    process::Command,
    signal::unix::{SignalKind, signal},
};

pub(crate) fn run(args: &[String]) -> Result<u8, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(launch(args))
        .map_err(|e| e.to_string())
}

async fn launch(args: &[String]) -> io::Result<u8> {
    let (program, args) = args
        .split_first()
        .ok_or_else(|| io::Error::other("formalization_sandbox_child_missing"))?;
    let routes = match env::var("FORMALIZATION_MODEL_ROUTES") {
        Ok(value) => serde_json::from_str::<Vec<String>>(&value).map_err(io::Error::other)?,
        Err(env::VarError::NotPresent) => vec!["/v1/responses".into()],
        Err(e) => return Err(io::Error::other(e)),
    };
    let control = env::var("FORMALIZATION_CONTROL_PORT")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u16>())
        .transpose()
        .map_err(io::Error::other)?;
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    relay::start(routes, control).await?;
    let mut command = Command::new(program);
    command.args(args).kill_on_drop(true);
    if let Some(path) = env::var_os("FORMALIZATION_ROLE_STDIN") {
        command.stdin(Stdio::from(fs::File::open(path)?));
        command.env_remove("FORMALIZATION_ROLE_STDIN");
    }
    // Python's close_fds=True also kept all inherited mount/socket descriptors out of the agent.
    let max_fd = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    unsafe {
        command.pre_exec(move || {
            if libc::syscall(
                libc::SYS_close_range,
                3_u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
            {
                if max_fd <= 0 {
                    return Err(io::Error::last_os_error());
                }
                for fd in 3..(max_fd as i32) {
                    if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0
                        && io::Error::last_os_error().raw_os_error() != Some(libc::EBADF)
                    {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    let pid = child
        .id()
        .ok_or_else(|| io::Error::other("formalization_sandbox_child_missing"))?
        as i32;
    loop {
        let signum = tokio::select! {
            status = child.wait() => {
                let status = status?;
                return Ok(status.code().unwrap_or_else(||128+status.signal().unwrap_or(1)) as u8);
            }
            _ = term.recv() => libc::SIGTERM,
            _ = interrupt.recv() => libc::SIGINT,
        };
        // wait() reaps the child. Its PID remains ours until that branch completes.
        unsafe {
            libc::kill(pid, signum);
        }
    }
}
