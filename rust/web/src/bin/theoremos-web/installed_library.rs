//! Browse the same pinned release used for proof preparation.
mod contexts;
mod fallback;
mod search;

use crate::{ReadError, identity::digest};
use serde_json::{Value, json};
use std::{env, path::Path, sync::LazyLock};
use theoremos_library::{author::OpenRelease, io, lean_task};
use url::Url;

const INVALID: ReadError = ReadError::Http(400, "研究请求格式无效。");
const PAGINATION: ReadError = ReadError::Http(400, "分页参数无效。");
static LABELS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../resources/theorem-os-library/module-labels.json"
    ))
    .expect("bundled module labels")
});

pub(super) fn open() -> Result<OpenRelease, String> {
    let file = env::var_os("THEOREMOS_LIBRARY_CATALOG").filter(|value| !value.is_empty());
    let pin = env::var("THEOREMOS_LIBRARY_CATALOG_SHA256")
        .ok()
        .filter(|value| !value.is_empty());
    let release = match (file, pin) {
        (Some(file), Some(pin)) => OpenRelease::open(Path::new(&file), &pin)?,
        (None, None) => {
            let path = io::resolve(Path::new(
                "resources/theorem-os-library/release/catalog.json",
            ))?;
            let manifest = io::text(&path, 128 * 1024 * 1024)?;
            OpenRelease::from_text(
                path.to_string_lossy().into_owned(),
                &manifest,
                &digest(&manifest),
            )?
        }
        _ => return Err("web_library_catalog_pin_missing".into()),
    };
    if Some(release.manifest().environment_digest.as_str())
        != lean_task::environment_digest("mathlib")
    {
        return Err("web_library_release_changed".into());
    }
    Ok(release)
}

pub(super) enum Route {
    Directory,
    Module,
    Missing,
}

impl Route {
    pub(super) fn new(tail: &[&str]) -> Self {
        match tail {
            [] => Self::Directory,
            ["module"] => Self::Module,
            _ => Self::Missing,
        }
    }
}

fn info(release: &OpenRelease) -> Value {
    let mut library = release.identity().clone();
    let manifest = release.manifest();
    library["environment"] = "mathlib".into();
    library["toolchain"] = manifest.toolchain().into();
    library["moduleCount"] = manifest.modules.len().into();
    library["declarationCount"] = manifest
        .modules
        .iter()
        .map(|module| module.entries.len())
        .sum::<usize>()
        .into();
    library
}

fn module_name(file: &str) -> String {
    file.trim_start_matches("Submission/Library/")
        .trim_end_matches(".lean")
        .replace('/', ".")
}

fn area(name: &str) -> &str {
    name.split('.').nth(1).unwrap_or_default()
}

fn module_info(module: &theoremos_library::author::Module, name: &str) -> Value {
    let mut metadata = json!(module);
    metadata["name"] = name.into();
    metadata["area"] = area(name).into();
    metadata["import"] = format!("import Submission.Library.{name}").into();
    metadata
}

fn query(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find_map(|(key, value)| (key == name).then(|| value.into_owned()))
}

fn number(url: &Url, key: &str) -> Result<Option<usize>, ReadError> {
    query(url, key)
        .map(|value| {
            if !(1..=9).contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(PAGINATION);
            }
            value.parse().map_err(|_| PAGINATION)
        })
        .transpose()
}

struct Directory {
    text: String,
    area: String,
    environment: String,
    offset: usize,
    limit: usize,
}

impl Directory {
    fn parse(url: &Url) -> Result<Self, ReadError> {
        let offset = number(url, "offset")?.unwrap_or(0);
        let limit = number(url, "limit")?.unwrap_or(24);
        number(url, "after")?;
        if !(1..=100).contains(&limit) {
            return Err(INVALID);
        }
        Ok(Self {
            text: query(url, "q").unwrap_or_default(),
            area: query(url, "area").unwrap_or_default().to_lowercase(),
            environment: query(url, "environment").unwrap_or_default(),
            offset,
            limit,
        })
    }
}

fn directory(release: &OpenRelease, options: Directory) -> Value {
    let catalog_digest = release.identity()["catalogDigest"]
        .as_str()
        .expect("catalog identity");
    let text = options.text.to_lowercase();
    let tokens: Vec<_> = text.split_whitespace().collect();
    let matching = |text: &str| {
        let lower = text.to_lowercase();
        tokens.iter().all(|token| lower.contains(token))
    };
    let search = (!tokens.is_empty()).then(|| search::Query::new(&options.text));
    let mut areas = std::collections::BTreeSet::new();
    let mut hits = Vec::new();
    for module in &release.manifest().modules {
        let name = module_name(&module.file);
        areas.insert(area(&name).to_owned());
        if !area(&name).to_lowercase().contains(&options.area)
            || !(options.environment.is_empty() || options.environment == "mathlib")
        {
            continue;
        }
        let mut interfaces = Vec::new();
        let alias = search.is_some() && search::module_alias(&name, &options.text);
        if let Some(query) = &search {
            for entry in &module.entries {
                let (score, summary) = if let Some(indexed) =
                    search::index_entry(catalog_digest, &module.file, &module.sha256, &entry.name)
                {
                    (
                        query.score(&indexed.text, &entry.name),
                        json!(indexed.summary),
                    )
                } else {
                    let (text, summary) = fallback::interface(entry);
                    (query.score(&text, &entry.name), summary)
                };
                if score > 0 {
                    interfaces.push((score == 3, json!({"name":entry.name,"summary":summary})));
                }
            }
        }
        if !tokens.is_empty() && interfaces.is_empty() && !alias {
            let labels = &LABELS[&name];
            let mut metadata = vec![name.clone(), module.file.clone()];
            for locale in ["zh", "en"] {
                for key in ["title", "description"] {
                    if let Some(text) = labels[locale][key].as_str() {
                        metadata.push(text.to_owned());
                    }
                }
            }
            metadata.extend(module.declarations.iter().cloned());
            metadata.extend(module.entries.iter().map(entry_text));
            if !matching(&metadata.join("\n")) {
                continue;
            }
        }
        let exact = interfaces.iter().any(|(exact, _)| *exact);
        hits.push((exact, alias, module, name, interfaces));
    }
    hits.sort_by_key(|(exact, alias, ..)| (!exact, !alias));
    let total = hits.len();
    let items: Vec<_> = hits
        .into_iter()
        .skip(options.offset)
        .take(options.limit)
        .map(|(_, _, module, name, mut interfaces)| {
            let mut summary = module_info(module, &name);
            let fields = summary.as_object_mut().expect("module metadata object");
            fields.remove("declarations");
            fields.remove("entries");
            let mut preview = Vec::new();
            if !tokens.is_empty() {
                preview.extend(
                    module
                        .entries
                        .iter()
                        .filter(|entry| matching(&entry_text(entry)))
                        .take(3),
                );
            }
            if preview.is_empty() {
                preview.extend(module.entries.iter().take(3));
            }
            interfaces.sort_by_key(|(exact, _)| !exact);
            summary["entryCount"] = module.entries.len().into();
            summary["declarationCount"] = module.declarations.len().into();
            summary["preview"] = json!(preview);
            summary["matchingInterfaceCount"] = interfaces.len().into();
            summary["matchingInterfaces"] = json!(
                interfaces
                    .into_iter()
                    .take(3)
                    .map(|(_, item)| item)
                    .collect::<Vec<_>>()
            );
            summary
        })
        .collect();
    let mut result = json!({
        "library":info(release),"items":items,"areas":areas,
        "total":total,"offset":options.offset,"limit":options.limit,
    });
    if options.offset + options.limit < total {
        result["nextOffset"] = (options.offset + options.limit).into();
    }
    result
}

fn entry_text(entry: &theoremos_library::author::Entry) -> String {
    format!("{} {} {}", entry.name, entry.ty, entry.description)
}

struct ModuleQuery {
    file: String,
    digest: String,
    source: bool,
}

impl ModuleQuery {
    fn parse(url: &Url) -> Result<Self, ReadError> {
        let mut file = String::new();
        let mut digest = String::new();
        let mut view = None;
        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "file" => file = value.into_owned(),
                "catalogDigest" => digest = value.into_owned(),
                "view" => view = Some(value.into_owned()),
                _ => return Err(INVALID),
            }
        }
        if file.is_empty()
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            || !matches!(view.as_deref(), None | Some("metadata" | "source"))
        {
            return Err(INVALID);
        }
        Ok(Self {
            file,
            digest,
            source: view.as_deref() == Some("source"),
        })
    }
}

fn detail(release: &OpenRelease, query: ModuleQuery) -> Result<Value, ReadError> {
    if release.identity()["catalogDigest"] != query.digest {
        return Err(ReadError::Http(
            409,
            "库版本已改变，请返回目录重新选择模块。",
        ));
    }
    let module = release
        .manifest()
        .modules
        .iter()
        .find(|module| module.file == query.file)
        .ok_or(ReadError::Http(404, "现有 Lean 库中没有此模块。"))?;
    let source = release.module_source(module).map_err(|_| {
        if query.source {
            ReadError::Http(
                503,
                "模块源码读取失败或与固定版本不一致，请检查服务的库文件后重试。",
            )
        } else {
            context_error()
        }
    })?;
    let library = info(release);
    let item = if query.source {
        json!({"library":library,"file":module.file,"sourceDigest":module.sha256,"source":source})
    } else {
        let metadata = module_info(module, &module_name(&module.file));
        let entries = metadata["entries"].as_array().expect("catalog entries");
        let mut detail = contexts::declarations(&source, entries).map_err(|_| context_error())?;
        detail["library"] = library;
        detail["module"] = metadata;
        detail
    };
    Ok(json!({"item":item}))
}

fn context_error() -> ReadError {
    ReadError::Http(
        503,
        "声明与定义源码读取失败或与固定版本不一致，请检查服务的库文件后重试。",
    )
}

pub(super) fn read(url: &Url, route: Route) -> Result<Value, ReadError> {
    let catalog = || {
        open().map_err(|_| {
            ReadError::Http(
                503,
                "现有 Lean 库目录读取失败，请检查服务的库版本配置后重试。",
            )
        })
    };
    match route {
        Route::Directory => {
            let query = Directory::parse(url)?;
            Ok(directory(&catalog()?, query))
        }
        Route::Module => {
            let query = ModuleQuery::parse(url)?;
            detail(&catalog()?, query)
        }
        Route::Missing => Err(ReadError::Http(404, "现有 Lean 库读取地址不存在。")),
    }
}
