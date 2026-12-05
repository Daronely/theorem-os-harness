//! Static responses for the workbench. The HTTP host dispatches here after origin and session checks.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use brotli::{CompressorReader, Decompressor};
use flate2::{Compression, GzBuilder};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

const PAGE_MISSING: &str = "页面不存在，请先运行 bun run build:web。";
const FILE_MISSING: &str = "文件不存在。";
static IMMUTABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(?:[a-z][a-z0-9-]*\.[a-f0-9]{16}\.(?:js|css)|assets/(?:mark|favicon)\.[a-f0-9]{12}\.svg|chunks/[A-Za-z0-9_-]+-[A-Z0-9]{8}\.js)$"
).unwrap()
});

fn cache_control(relative: &str) -> &'static str {
    if relative.starts_with("assets/katex/") || IMMUTABLE.is_match(relative) {
        "public, max-age=31536000, immutable, no-transform"
    } else if relative.starts_with("assets/") {
        "public, max-age=86400, stale-while-revalidate=604800, no-transform"
    } else {
        "no-cache, no-transform"
    }
}

pub fn encoding(header: &str) -> Option<&'static str> {
    let mut weights = [None; 3];
    for part in header.split(',') {
        let mut fields = part.trim().split(';');
        let name = fields.next().unwrap_or("").trim();
        let Some(index) = ["br", "gzip", "*"]
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        let q = fields
            .find_map(|field| {
                let (key, value) = field.trim().split_once('=')?;
                key.eq_ignore_ascii_case("q")
                    .then(|| value.trim().parse::<f64>().unwrap_or(0.0))
            })
            .unwrap_or(1.0);
        weights[index] = Some(q > 0.0);
    }
    ["br", "gzip"]
        .into_iter()
        .enumerate()
        .find_map(|(i, s)| weights[i].or(weights[2]).unwrap_or(false).then_some(s))
}

#[derive(Default)]
pub struct Reply {
    pub status: u32,
    pub headers: HashMap<String, String>,
    pub body: Option<Vec<u8>>,
    pub error: Option<String>,
}
impl Reply {
    fn missing(message: &str) -> Self {
        Self {
            status: 404,
            error: Some(message.into()),
            ..Self::default()
        }
    }
}

#[derive(PartialEq)]
struct Identity {
    dev: u64,
    ino: u64,
    size: u64,
    seconds: i64,
    nanos: i64,
}
impl From<&Metadata> for Identity {
    fn from(stat: &Metadata) -> Self {
        Self {
            dev: stat.dev(),
            ino: stat.ino(),
            size: stat.len(),
            seconds: stat.mtime(),
            nanos: stat.mtime_nsec(),
        }
    }
}

struct Asset {
    id: Identity,
    etag: String,
    plain: Vec<u8>,
    br: Option<Vec<u8>>,
    gzip: Option<Vec<u8>>,
}
fn read_brotli(file: &Path, plain: &[u8]) -> io::Result<Vec<u8>> {
    let mut sidecar = file.as_os_str().to_owned();
    sidecar.push(".br");
    if let Ok(mut encoded) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(sidecar)
        && encoded.metadata()?.is_file()
    {
        let mut bytes = Vec::new();
        encoded.read_to_end(&mut bytes)?;
        let mut decoded = Vec::new();
        if Decompressor::new(bytes.as_slice(), 4096)
            .take(plain.len() as u64 + 1)
            .read_to_end(&mut decoded)
            .is_ok()
            && decoded == plain
        {
            return Ok(bytes);
        }
    }
    let mut bytes = Vec::new();
    CompressorReader::new(plain, 4096, 9, 22).read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl Asset {
    fn load(mut input: File, file: &Path, id: Identity, extension: &str) -> io::Result<Self> {
        let mut plain = Vec::new();
        input.read_to_end(&mut plain)?;
        let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(&plain));
        let (br, gzip) =
            if plain.len() > 1024 && matches!(extension, "html" | "js" | "css" | "svg" | "txt") {
                let br = read_brotli(file, &plain)?;
                let mut writer = GzBuilder::new()
                    .operating_system(3)
                    .write(Vec::new(), Compression::best());
                writer.write_all(&plain)?;
                (Some(br), Some(writer.finish()?))
            } else {
                (None, None)
            };
        Ok(Self {
            id,
            etag: hash[..27].into(),
            plain,
            br,
            gzip,
        })
    }
    fn reply(
        &self,
        relative: &str,
        content_type: &str,
        accept: &str,
        validator: &str,
        head: bool,
    ) -> Reply {
        let coding = self.br.as_ref().and_then(|_| encoding(accept));
        let etag = match coding {
            Some(c) => format!("\"{}-{c}\"", self.etag),
            None => format!("\"{}\"", self.etag),
        };
        let matches = validator
            .split(',')
            .any(|t| t.trim().strip_prefix("W/").unwrap_or(t.trim()) == etag);
        let mut headers: HashMap<_, _> = [
            ("Content-Type".into(), content_type.into()),
            ("ETag".into(), etag),
            ("Cache-Control".into(), cache_control(relative).into()),
        ]
        .into();
        if self.br.is_some() {
            headers.insert("Vary".into(), "Accept-Encoding".into());
        }
        if matches {
            return Reply {
                status: 304,
                headers,
                ..Reply::default()
            };
        }
        let body = match coding {
            Some("br") => self.br.as_ref().unwrap(),
            Some("gzip") => self.gzip.as_ref().unwrap(),
            _ => &self.plain,
        };
        if let Some(c) = coding {
            headers.insert("Content-Encoding".into(), c.into());
        }
        headers.insert("Content-Length".into(), body.len().to_string());
        Reply {
            status: 200,
            headers,
            body: (!head).then(|| body.clone()),
            error: None,
        }
    }
}

pub fn asset_path(relative: &str) -> Option<PathBuf> {
    let mut name = PathBuf::new();
    for part in Path::new(relative).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(s) => name.push(s),
            Component::ParentDir if name.pop() => {}
            _ => return None,
        }
    }
    (!name.as_os_str().is_empty()).then_some(name)
}

#[derive(Default)]
pub struct StaticFiles {
    cache: HashMap<PathBuf, Asset>,
}

impl StaticFiles {
    pub fn serve(
        &mut self,
        root: &Path,
        relative: &str,
        accept: &str,
        validator: &str,
        head: bool,
    ) -> io::Result<Reply> {
        let Some(name) = asset_path(relative) else {
            return Ok(Reply::missing(PAGE_MISSING));
        };
        let path = root.join(&name);
        let handle = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
        {
            Ok(h) => h,
            Err(_) => return Ok(Reply::missing(PAGE_MISSING)),
        };
        let stat = handle.metadata()?;
        if !stat.is_file() {
            return Ok(Reply::missing(PAGE_MISSING));
        }
        // Check the actual opened file so changing an intermediate link cannot substitute bytes.
        let real = fs::read_link(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
        let actual = match real.strip_prefix(fs::canonicalize(root)?) {
            Ok(p) => p,
            Err(_) => return Ok(Reply::missing(FILE_MISSING)),
        };
        let ext = name.extension().and_then(|s| s.to_str()).unwrap_or("");
        let classic = name.starts_with("classics") && actual.starts_with("classics");
        let content_type = match ext {
            "html" => "text/html; charset=utf-8",
            "js" => "text/javascript; charset=utf-8",
            "wasm" if name.starts_with("browser") => "application/wasm",
            "css" => "text/css; charset=utf-8",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "woff2" => "font/woff2",
            "txt" => "text/plain; charset=utf-8",
            "lean" if classic => "text/plain; charset=utf-8",
            "json" if classic => "application/json; charset=utf-8",
            _ => return Ok(Reply::missing(FILE_MISSING)),
        };
        let id = Identity::from(&stat);
        if !self.cache.get(&path).is_some_and(|a| a.id == id) {
            let asset = Asset::load(handle, &path, id, ext)?;
            self.cache.insert(path.clone(), asset);
        }
        Ok(self.cache[&path].reply(
            &name.to_string_lossy(),
            content_type,
            accept,
            validator,
            head,
        ))
    }
}
