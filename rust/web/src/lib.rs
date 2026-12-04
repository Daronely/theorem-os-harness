pub mod community;
pub mod static_files;

#[cfg(not(test))]
mod addon {
    use crate::static_files::StaticFiles;
    use napi::{Error, Result, bindgen_prelude::Buffer};
    use napi_derive::napi;
    use std::{collections::HashMap, path::Path};
    #[napi(object)]
    pub struct StaticReply {
        pub status: u32,
        pub headers: HashMap<String, String>,
        pub body: Option<Buffer>,
        pub error: Option<String>,
    }
    #[napi]
    #[derive(Default)]
    pub struct WorkbenchStatic {
        files: StaticFiles,
    }
    #[napi]
    impl WorkbenchStatic {
        #[napi(constructor)]
        pub fn new() -> Self {
            Self::default()
        }
        #[napi]
        pub fn serve(
            &mut self,
            root: String,
            relative: String,
            accept: String,
            validator: String,
            head: bool,
        ) -> Result<StaticReply> {
            let r = self
                .files
                .serve(Path::new(&root), &relative, &accept, &validator, head)
                .map_err(|e| Error::from_reason(e.to_string()))?;
            Ok(StaticReply {
                status: r.status,
                headers: r.headers,
                body: r.body.map(Buffer::from),
                error: r.error,
            })
        }
    }
}

#[cfg(not(test))]
mod read_api {
    use super::community::{Community, ReadError};
    use napi::{Error, Result};
    use napi_derive::napi;
    use serde_json::{Value, json};
    use std::path::Path;
    #[napi(object)]
    pub struct CommunityRequest {
        pub root: String,
        pub path: String,
        pub now: f64,
        pub actor: Option<String>,
        pub admin: bool,
        pub checker: bool,
        pub locale: String,
        pub limits: Value,
    }
    #[napi]
    pub fn read_community(req: CommunityRequest) -> Result<Value> {
        let response = Community::new(
            Path::new(&req.root),
            req.now as i64,
            req.checker,
            &req.locale,
            req.limits,
        )
        .and_then(|store| store.read(&req.path, req.actor.as_deref(), req.admin));
        match response {
            Ok(body) => Ok(json!({"status":200,"body":body})),
            Err(ReadError::Http(status, error)) => {
                Ok(json!({"status":status,"body":{"error":error}}))
            }
            Err(ReadError::Invalid(e)) => Err(Error::from_reason(e)),
        }
    }
}

#[cfg(not(test))]
mod session_writer {
    use napi::{Error, Result};
    use napi_derive::napi;
    use std::{
        io::{BufRead, BufReader, Write},
        net::Shutdown,
        os::unix::net::UnixStream,
    };
    #[napi]
    pub struct WebSessionWriter {
        stream: BufReader<UnixStream>,
    }
    #[napi]
    impl WebSessionWriter {
        #[napi(constructor)]
        pub fn new(socket: String) -> Result<Self> {
            Ok(Self {
                stream: BufReader::new(
                    UnixStream::connect(socket).map_err(|e| Error::from_reason(e.to_string()))?,
                ),
            })
        }
        #[napi]
        pub fn update(&mut self, message: String) -> Result<String> {
            let mut send = || -> std::io::Result<String> {
                self.stream.get_mut().write_all(message.as_bytes())?;
                self.stream.get_mut().write_all(b"\n")?;
                let mut answer = String::new();
                if self.stream.read_line(&mut answer)? == 0 {
                    return Err(std::io::Error::other("Session service closed"));
                }
                Ok(answer)
            };
            send().map_err(|e| {
                let _ = self.stream.get_mut().shutdown(Shutdown::Both);
                Error::from_reason(e.to_string())
            })
        }
    }
}

#[cfg(not(test))]
mod community_admission;
#[cfg(not(test))]
mod community_admission_addon;
#[cfg(not(test))]
mod community_check;
#[cfg(not(test))]
mod community_lock;
#[cfg(not(test))]
mod record_file;

#[cfg(not(test))]
mod shared_community_guard {
    use napi::{Error, Result};
    use napi_derive::napi;
    use std::{fs::File, path::Path};

    #[napi]
    pub struct CommunityWriteLock {
        lock: Option<File>,
    }
    #[napi]
    impl CommunityWriteLock {
        #[napi(constructor)]
        pub fn new(root: String) -> Result<Self> {
            Ok(Self {
                lock: Some(
                    super::community_lock::lock(Path::new(&root))
                        .map_err(|e| Error::from_reason(e.to_string()))?,
                ),
            })
        }
        #[napi]
        pub fn release(&mut self) {
            self.lock.take();
        }
    }
}

#[cfg(not(test))]
mod run_lifecycle;
