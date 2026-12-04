//! Generates unchecked Lean module sources for box and witness claims.
use num_bigint::BigInt;
use num_traits::ToPrimitive;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs, io::Write, path::Path, sync::LazyLock};

type Res<T> = Result<T, String>;
const MAX_INPUT: usize = 64_000_000;
fn invalid(s: impl std::fmt::Display) -> String {
    format!("math_kernel_certificate_invalid: {s}")
}
const RESERVED: &str = "at by do else end fun have if in let match show then with from where deriving theorem lemma def abbrev instance axiom opaque example namespace section open import variable universe mutual structure inductive class calc suffices return for unless try catch finally break continue mut Type Prop Sort";
static FORBIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)(?:sorry|admit|native_decide|axiom|opaque|unsafe|implemented_by|extern|trustCompiler|ofReduceBool|ofReduceNat|reduceBool|reduceNat|import|macro|macro_rules|syntax|elab|elab_rules|notation|infix|infixl|infixr|prefix|postfix|initialize|builtin_initialize|set_option|namespace|section|open|end|variable|universe|mutual|attribute|export|private|protected|instance|local|scoped)(?-u:\b)|--|/-|#").unwrap()
});
static DEF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:noncomputable[ \t]+)?(?:def|theorem|lemma|abbrev)[ \t]+([^ \t:({\[]+)")
        .unwrap()
});
fn reserved(s: &str) -> bool {
    RESERVED.split_ascii_whitespace().any(|r| r == s)
}
fn ident(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"_'".contains(c))
}
fn var(s: &str) -> bool {
    ident(s)
        && s.len() <= 32
        && s.as_bytes()[0].is_ascii_lowercase()
        && !reserved(s)
        && !s.starts_with("kc_")
}
fn module_path(s: &str) -> bool {
    s.len() <= 240
        && s.strip_suffix(".lean").is_some_and(|v| {
            v.split('/').all(|part| {
                let b = part.as_bytes();
                !b.is_empty()
                    && b[0].is_ascii_uppercase()
                    && b[1..]
                        .iter()
                        .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
            })
        })
}
fn module_name(s: &str) -> String {
    s.trim_end_matches(".lean").replace('/', ".")
}
fn string<'a>(v: &'a Value, k: &str) -> Res<&'a str> {
    v[k].as_str()
        .ok_or_else(|| invalid(format!("{k}: expected string")))
}
fn array<'a>(v: &'a Value, k: &str) -> Res<&'a Vec<Value>> {
    v[k].as_array()
        .ok_or_else(|| invalid(format!("{k}: expected array")))
}
fn strs<'a>(
    v: &'a Value,
    k: &str,
    min: usize,
    max: usize,
    check: impl Fn(&str) -> bool,
) -> Res<Vec<&'a str>> {
    let a = array(v, k)?;
    if !(min..=max).contains(&a.len()) {
        return Err(invalid(format!("{k}: invalid length")));
    }
    a.iter()
        .enumerate()
        .map(|(i, x)| {
            x.as_str()
                .filter(|s| check(s))
                .ok_or_else(|| invalid(format!("{k}.{i}: invalid value")))
        })
        .collect()
}
fn fields(v: &Value, allowed: &str) -> Res<()> {
    let keys = v
        .as_object()
        .ok_or_else(|| invalid("expected object"))?
        .keys();
    if let Some(k) = keys
        .into_iter()
        .find(|k| !allowed.split_ascii_whitespace().any(|item| item == *k))
    {
        return Err(invalid(format!("Unrecognized key: {k}")));
    }
    Ok(())
}
fn int(n: &Value) -> Option<BigInt> {
    if let Some(s) = n.as_str() {
        let d = s.strip_prefix('-').unwrap_or(s);
        if s == "-0"
            || d.is_empty()
            || d.len() > 100
            || !d.bytes().all(|c| c.is_ascii_digit())
            || (d.len() > 1 && d.starts_with('0'))
        {
            return None;
        }
        s.parse().ok()
    } else {
        n.as_f64()
            .filter(|f| f.abs() <= 9_007_199_254_740_991. && f.fract() == 0.)
            .map(|f| BigInt::from(f as i64))
    }
}
struct Range<'a> {
    name: &'a str,
    lo: BigInt,
    hi: BigInt,
}
impl<'a> Range<'a> {
    fn parse(v: &'a Value) -> Res<Self> {
        fields(v, "name lo hi")?;
        let name = string(v, "name")?;
        if !var(name) {
            return Err(invalid("invalid or reserved variable name"));
        }
        let get = |k: &str| {
            int(&v[k])
                .ok_or_else(|| invalid(format!("{k}: expected a safe integer or decimal string")))
        };
        let (lo, hi) = (get("lo")?, get("hi")?);
        if lo > hi {
            return Err(invalid(format!("empty range for {name}")));
        }
        Ok(Self { name, lo, hi })
    }
    fn size(&self) -> BigInt {
        &self.hi - &self.lo + 1
    }
    fn quant(&self, lo: &BigInt, hi: &BigInt) -> String {
        let x = self.name;
        format!("∀ {x} : Int, ({lo} : Int) ≤ {x} → {x} ≤ ({hi} : Int) → ")
    }
}
struct Spec<'a> {
    name: &'a str,
    check: &'a str,
    defs: &'a str,
    imports: Vec<&'a str>,
    modules: Vec<&'a str>,
    library: Option<&'a str>,
    ranges: Vec<Range<'a>>,
    witness: Vec<&'a str>,
    rows: &'a [Value],
    per: usize,
}
fn parse(v: &Value) -> Res<Spec<'_>> {
    let claim = string(v, "claim")?;
    let is_box = claim == "box";
    if !is_box && claim != "witnesses" {
        return Err(invalid("unknown claim"));
    }
    let common = "schema name imports definitions check modules kernelModule claim";
    fields(
        v,
        &format!(
            "{common} {}",
            if is_box {
                "variables pointsPerChunk"
            } else {
                "variable witnesses rows rowsPerChunk"
            }
        ),
    )?;
    if string(v, "schema")? != "theorem-os.kernel-certificate.v1" {
        return Err(invalid("invalid schema"));
    }
    let name = string(v, "name")?;
    let parts: Vec<_> = name.split('.').collect();
    if name.len() > 160
        || parts.len() > 8
        || parts[0] == "KernelCompute"
        || parts.iter().any(|s| !ident(s) || reserved(s))
    {
        return Err(invalid("expected a dotted Lean name outside KernelCompute"));
    }
    let check = string(v, "check")?;
    if check.is_empty()
        || check.encode_utf16().count() > 16000
        || check.contains(['\r', '\n'])
        || FORBIDDEN.is_match(check)
    {
        return Err(invalid(
            "check must be one line without comments, commands or trust escapes",
        ));
    }
    let defs = if v.get("definitions").is_some() {
        string(v, "definitions")?
    } else {
        ""
    };
    if defs.encode_utf16().count() > 64000 || FORBIDDEN.is_match(defs) {
        return Err(invalid(
            "definitions contain a forbidden command, attribute, comment or trust escape",
        ));
    }
    let mut declared = false;
    for line in defs.split('\n').filter(|line| !line.trim().is_empty()) {
        if line.starts_with(char::is_whitespace) {
            if !declared {
                return Err(invalid("definitions must start with a declaration"));
            }
            continue;
        }
        let prefix = format!("{name}.");
        let local = DEF
            .captures(line)
            .and_then(|cap| cap.get(1))
            .and_then(|id| id.as_str().strip_prefix(&prefix))
            .unwrap_or("");
        if !local.split('.').all(|s| ident(s) && !reserved(s))
            || matches!(local.split('.').next(), Some("check" | "holds"))
            || local.starts_with("kc_")
        {
            return Err(invalid(format!(
                "definition lines must declare {name}.LOCAL (not check, holds or kc_*), continuation lines must be indented"
            )));
        }
        declared = true;
    }
    let modules = strs(v, "modules", 1, 64, module_path)?;
    let library = if v.get("kernelModule").is_some() {
        Some(string(v, "kernelModule")?)
    } else {
        None
    };
    if library.is_some_and(|k| !module_path(k)) {
        return Err(invalid("invalid kernelModule"));
    }
    let mut seen = HashSet::new();
    if !modules
        .iter()
        .copied()
        .chain(library)
        .all(|m| seen.insert(m))
    {
        return Err(invalid("module paths must be distinct"));
    }
    let imports = if v.get("imports").is_some() {
        strs(v, "imports", 0, 32, |s| {
            s.len() <= 240 && s.split('.').all(ident)
        })?
    } else {
        Vec::new()
    };
    let (ranges, witness, rows, default, max, key) = if is_box {
        let a = array(v, "variables")?;
        if !(1..=8).contains(&a.len()) {
            return Err(invalid("variables: invalid length"));
        }
        (
            a.iter().map(Range::parse).collect::<Res<_>>()?,
            vec![],
            &[][..],
            40_000,
            250_000,
            "pointsPerChunk",
        )
    } else {
        (
            vec![Range::parse(&v["variable"])?],
            strs(v, "witnesses", 1, 8, var)?,
            array(v, "rows")?.as_slice(),
            500,
            1000,
            "rowsPerChunk",
        )
    };
    seen.clear();
    if !ranges
        .iter()
        .map(|r| r.name)
        .chain(witness.iter().copied())
        .all(|s| seen.insert(s))
    {
        return Err(invalid("variable and witness names must be distinct"));
    }
    let per = if let Some(raw) = v.get(key) {
        raw.as_f64()
            .filter(|n| n.fract() == 0. && *n >= 1. && *n <= max as f64)
            .ok_or_else(|| invalid(format!("{key}: out of range")))? as usize
    } else {
        default
    };
    Ok(Spec {
        name,
        check,
        defs,
        imports,
        modules,
        library,
        ranges,
        witness,
        rows,
        per,
    })
}
struct Chunk {
    lo: BigInt,
    hi: BigInt,
    points: usize,
}
struct Module {
    path: String,
    source: String,
    meta: Value,
}
struct Plan {
    meta: Value,
    modules: Vec<Module>,
}
fn module(
    path: &str,
    role: &str,
    imports: &[String],
    body: &[String],
    chunks: &[Chunk],
    covered: &[usize],
) -> Res<Module> {
    let mut source = String::new();
    for i in imports {
        source += &format!("import {i}\n")
    }
    if !imports.is_empty() {
        source.push('\n')
    }
    source += &body.join("\n\n");
    source.push('\n');
    let bytes = source.len();
    if bytes > 16_000_000 {
        return Err(invalid(format!(
            "{path} would have {bytes} bytes, above 16000000; list more modules"
        )));
    }
    let mut meta = json!({"path":path,"module":module_name(path),"role":role,"imports":imports,"bytes":bytes,"sha256":format!("{:x}",Sha256::digest(source.as_bytes())),"points":covered.iter().map(|&i|chunks[i].points).sum::<usize>()});
    if let (Some(&a), Some(&b)) = (covered.first(), covered.last()) {
        meta["chunks"] =
            json!({"first":a,"last":b,"lo":chunks[a].lo.to_string(),"hi":chunks[b].hi.to_string()})
    }
    Ok(Module {
        path: path.into(),
        meta,
        source,
    })
}
fn plan(v: &Value) -> Res<Plan> {
    let s = parse(v)?;
    let outer = &s.ranges[0];
    let inner = &s.ranges[1..];
    let size = outer.size();
    let product: BigInt = inner.iter().map(Range::size).product();
    let per = BigInt::from(s.per);
    if product > per {
        return Err(invalid(format!(
            "inner box has {product} points, above pointsPerChunk {per}; put the largest range first"
        )));
    }
    let m = s.witness.len();
    let is_box = m == 0;
    if !is_box && BigInt::from(s.rows.len()) != size {
        return Err(invalid(format!(
            "rows has {} entries but {} ranges over {size} values",
            s.rows.len(),
            outer.name
        )));
    }
    let width = per / &product;
    let count: BigInt = (&size + &width - 1) / &width;
    if count > 8192.into() {
        return Err(invalid(format!(
            "{count} chunks exceed 8192; raise the chunk size or split the claim"
        )));
    }
    let count = count.to_usize().unwrap();
    let chunks: Vec<_> = (0..count)
        .map(|i| {
            let lo = &outer.lo + &width * i;
            let end: BigInt = &lo + &width - 1;
            let hi = end.min(outer.hi.clone());
            let points: BigInt = (&hi - &lo + 1) * &product;
            Chunk {
                lo,
                hi,
                points: points.to_usize().unwrap(),
            }
        })
        .collect();
    let name = s.name;
    let x = outer.name;
    let binders = s
        .ranges
        .iter()
        .map(|r| r.name)
        .chain(s.witness.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    let mut shared = vec![];
    if !s.defs.trim().is_empty() {
        shared.push(
            s.defs
                .trim()
                .split('\n')
                .map(|l| l.trim_end_matches([' ', '\t']))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    shared.push(format!(
        "noncomputable def {name}.check ({binders} : Int) : Bool :=\n  {}",
        s.check.trim()
    ));
    let row_type = if m == 1 {
        "Int".into()
    } else {
        format!("({})", vec!["Int"; m].join(" × "))
    };
    let predicate = if !is_box {
        let projs = (0..m)
            .map(|i| {
                format!(
                    "kc_r{}{}",
                    ".2".repeat(i),
                    if i + 1 < m { ".1" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        shared.push(format!("noncomputable def {name}.kc_row ({x} : Int) (kc_r : {row_type}) : Bool :=\n  {name}.check {x} {projs}"));
        format!("∃ kc_r, {name}.kc_row {x} kc_r = true")
    } else if !inner.is_empty() {
        let nested = inner
            .iter()
            .map(|r| {
                format!(
                    "KernelCompute.intIccAll ({} : Int) ({} : Int) fun {} => ",
                    r.lo, r.hi, r.name
                )
            })
            .collect::<String>();
        shared.push(format!("noncomputable def {name}.kc_inner ({x} : Int) : Bool :=\n  {nested}{name}.check {binders}"));
        format!("{name}.kc_inner {x} = true")
    } else {
        format!("{name}.check {x} = true")
    };
    let used = s.modules.len().min(count + 1);
    let groups = used - 1;
    let mut bodies = vec![vec![]; used];
    if s.library.is_none() {
        bodies[0].push(LIBRARY.trim().into())
    }
    bodies[0].append(&mut shared);
    let owner = |i: usize| {
        if groups == 0 {
            0
        } else {
            1 + i * groups / count
        }
    };
    let mut coverage = vec![vec![]; used];
    let kernel = "(by set_option maxHeartbeats 0 in decide +kernel)";
    let mut total = 0;
    let mut account = |t: String| -> Res<String> {
        total += t.len() + 2;
        if total > 128_000_000 {
            Err(invalid("generated sources exceed 128000000 bytes"))
        } else {
            Ok(t)
        }
    };
    let upto = |i| {
        if i == 0 {
            format!("{name}.kc_chunk_0")
        } else {
            format!("{name}.kc_upto_{i}")
        }
    };
    let mut finals = vec![];
    for (i, c) in chunks.iter().enumerate() {
        let statement = format!(
            "theorem {name}.kc_chunk_{i} : {}{predicate} :=\n  ",
            outer.quant(&c.lo, &c.hi)
        );
        let source = if is_box {
            format!("{statement}KernelCompute.intIccAll_eq_true.mp {kernel}")
        } else {
            let start = (&c.lo - &outer.lo).to_usize().unwrap();
            let mut rows = vec![];
            for position in start..start + c.points {
                let err = || invalid(format!("rows[{position}] must list {m} integers"));
                let row = s.rows[position]
                    .as_array()
                    .filter(|r| r.len() == m)
                    .ok_or_else(err)?;
                let literals = row
                    .iter()
                    .map(|item| {
                        let n = int(item).ok_or_else(err)?;
                        Ok(if n < BigInt::from(0) {
                            format!("(Int.negSucc {})", -n - 1)
                        } else {
                            format!("(Int.ofNat {n})")
                        })
                    })
                    .collect::<Res<Vec<_>>>()?;
                rows.push(if m == 1 {
                    literals.into_iter().next().unwrap()
                } else {
                    format!("({})", literals.join(", "))
                });
            }
            format!(
                "noncomputable def {name}.kc_rows_{i} : List {row_type} := [\n  {}]\n\n{statement}KernelCompute.listFromTo_icc (l := {name}.kc_rows_{i}) (stop := ({} : Int)) (by decide) {kernel}",
                rows.join(",\n  "),
                &c.hi + 1
            )
        };
        let j = owner(i);
        bodies[j].push(account(source)?);
        coverage[j].push(i);
        if i > 0 {
            finals.push(format!("theorem {} : {}{predicate} :=\n  KernelCompute.icc_split (by decide) {} {name}.kc_chunk_{i}",upto(i),outer.quant(&outer.lo,&c.hi),upto(i-1)))
        }
    }
    let last = upto(count - 1);
    let (statement, proof) = if !is_box {
        let names = s.witness.join(" ");
        let comma = s.witness.join(", ");
        let pattern = if m == 1 {
            comma.clone()
        } else {
            format!("⟨{comma}⟩")
        };
        (
            format!(
                "{}∃ {names} : Int, {name}.check {binders} = true",
                outer.quant(&outer.lo, &outer.hi)
            ),
            format!(
                "by\n  intro {x} kc_h kc_g\n  obtain ⟨{pattern}, kc_w⟩ := {last} {x} kc_h kc_g\n  exact ⟨{comma}, kc_w⟩"
            ),
        )
    } else {
        let stmt = format!(
            "{}{name}.check {binders} = true",
            s.ranges
                .iter()
                .map(|r| r.quant(&r.lo, &r.hi))
                .collect::<String>()
        );
        let proof = if inner.is_empty() {
            last
        } else {
            let intros = s
                .ranges
                .iter()
                .enumerate()
                .map(|(i, r)| format!("{} kc_h{i} kc_g{i}", r.name))
                .collect::<Vec<_>>()
                .join(" ");
            let mut p = format!("by\n  intro {intros}\n  have kc_v0 := {last} {x} kc_h0 kc_g0");
            for (i, r) in inner.iter().enumerate() {
                let j = i + 1;
                let h = if j == inner.len() {
                    "exact".into()
                } else {
                    format!("have kc_v{j} :=")
                };
                p += &format!(
                    "\n  {h} KernelCompute.intIccAll_eq_true.mp kc_v{i} {} kc_h{j} kc_g{j}",
                    r.name
                )
            }
            p
        };
        (stmt, proof)
    };
    finals.push(format!(
        "theorem {name}.holds : {statement} :={}{}",
        if proof.starts_with("by\n") {
            " "
        } else {
            "\n  "
        },
        proof
    ));
    for t in finals {
        bodies[used - 1].push(account(t)?);
    }
    let mut modules = vec![];
    if let Some(lib) = s.library {
        modules.push(module(
            lib,
            "library",
            &[],
            &[LIBRARY.trim().into()],
            &chunks,
            &[],
        )?);
    }
    let names = s.modules[..used]
        .iter()
        .map(|x| module_name(x))
        .collect::<Vec<_>>();
    for i in 0..used {
        let mut imports = if i == 0 {
            s.library
                .map(module_name)
                .into_iter()
                .chain(s.imports.iter().map(|s| s.to_string()))
                .collect::<Vec<_>>()
        } else if i == used - 1 {
            names[..i].to_vec()
        } else {
            vec![names[0].clone()]
        };
        let mut seen = HashSet::new();
        imports.retain(|s| seen.insert(s.clone()));
        let role = if used == 1 {
            "complete"
        } else if i == 0 {
            "shared"
        } else if i == used - 1 {
            "final"
        } else {
            "chunks"
        };
        modules.push(module(
            s.modules[i],
            role,
            &imports,
            &bodies[i],
            &chunks,
            &coverage[i],
        )?)
    }
    let final_module = s.modules[used - 1];
    let import = &names[used - 1];
    let usage = format!(
        "Import {import} and apply {name}.holds. Bridge {name}.check to the theorem with KernelCompute.intLe_eq_true, intLt_eq_true, intEq_eq_true and Bool.and_eq_true; only Lean acceptance of every module is evidence. Check the first chunk module before relying on the others; kernel memory grows with points per chunk."
    );
    let meta = json!({"schema":"theorem-os.kernel-certificate-plan.v1","trust":"unchecked-generated-source","claim":if is_box{"box"}else{"witnesses"},"name":name,"theorem":format!("{name}.holds"),"statement":statement,"check":format!("{name}.check"),"finalModule":final_module,"importModule":import,"chunkCount":count,"points":chunks.iter().map(|c|c.points).sum::<usize>(),"modules":modules.iter().map(|m|&m.meta).collect::<Vec<_>>(),"unusedModules":&s.modules[used..],"usage":usage});
    Ok(Plan { meta, modules })
}
fn canonical(root: &Path, relative: &str) -> Res<()> {
    let mut cur = root.to_path_buf();
    for component in Path::new(relative).components() {
        cur.push(component.as_os_str());
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.is_symlink() => {
                return Err(format!("math_kernel_certificate_path_invalid: {relative}"));
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
fn write(root: &Path, modules: &[Module], replace: bool) -> Res<(Vec<String>, Vec<String>)> {
    if !root.is_dir() {
        return Err("math_kernel_certificate_workspace_invalid".into());
    }
    let mut targets = vec![];
    for m in modules {
        canonical(root, &m.path)?;
        let f = root.join(&m.path);
        let same = match fs::symlink_metadata(&f) {
            Ok(meta) if !meta.is_file() => {
                return Err(format!("math_kernel_certificate_path_invalid: {}", m.path));
            }
            Ok(_) => {
                let contents = fs::read(&f).map_err(|e| e.to_string())?;
                let eq = contents == m.source.as_bytes();
                if !eq && !replace && !String::from_utf8_lossy(&contents).trim().is_empty() {
                    return Err(format!("math_kernel_certificate_target_exists: {}", m.path));
                }
                eq
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.to_string()),
        };
        targets.push((m, f, same));
    }
    let (mut written, mut unchanged) = (vec![], vec![]);
    for (m, f, same) in targets {
        if same {
            unchanged.push(m.path.clone());
            continue;
        }
        let dir = f.parent().unwrap();
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        canonical(root, &m.path)?;
        use std::os::unix::fs::PermissionsExt;
        let mut temp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o644))
            .tempfile_in(dir)
            .map_err(|e| e.to_string())?;
        temp.write_all(m.source.as_bytes())
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        temp.persist(&f).map_err(|e| e.to_string())?;
        fs::File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(|e| e.to_string())?;
        written.push(m.path.clone())
    }
    Ok((written, unchanged))
}
pub fn run(args: &[String]) -> Res<()> {
    let mut args = args.iter().map(String::as_str).peekable();
    if args.peek() == Some(&"kernel-certificate") {
        args.next();
    }
    let (mut input, mut json, mut workspace, mut print) = (None, None, None, None);
    let (mut replace, mut help) = (false, false);
    while let Some(arg) = args.next() {
        match arg {
            "--" if args.peek().is_none() => break,
            "--replace" => {
                replace = true;
                continue;
            }
            "--help" => {
                help = true;
                continue;
            }
            _ => (),
        }
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let target = match key {
            "--input" => &mut input,
            "--json" => &mut json,
            "--workspace" => &mut workspace,
            "--print" => &mut print,
            _ => return Err(format!("Unexpected argument '{arg}'")),
        };
        *target = Some(
            inline
                .or_else(|| args.next().filter(|s| !s.starts_with('-')))
                .ok_or_else(|| format!("Missing value for {key}"))?,
        );
    }
    if help {
        println!("{HELP}");
        return Ok(());
    }
    let text = match (
        input.filter(|s| !s.is_empty()),
        json.filter(|s| !s.is_empty()),
    ) {
        (Some(f), None) => crate::finite::read_input(f, MAX_INPUT)?,
        (None, Some(v)) => v.to_string(),
        _ => return Err("Supply exactly one of --input or --json".into()),
    };
    if text.len() > MAX_INPUT {
        return Err("math_kernel_certificate_input_too_large".into());
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut p = plan(&v)?;
    if let Some(path) = print.filter(|s| !s.is_empty()) {
        let m = p
            .modules
            .iter()
            .find(|m| m.path == path)
            .ok_or_else(|| "math_kernel_certificate_module_unknown".to_string())?;
        print!("{}", m.source);
        return Ok(());
    }
    p.meta["inputDigest"] = json!(format!("{:x}", Sha256::digest(text.as_bytes())));
    if let Some(path) = workspace.filter(|s| !s.is_empty()) {
        let root = fs::canonicalize(path).map_err(|e| e.to_string())?;
        let (written, unchanged) = write(&root, &p.modules, replace)?;
        p.meta["written"] = json!(written);
        p.meta["unchanged"] = json!(unchanged);
    } else {
        p.meta["dryRun"] = json!(true)
    }
    println!("{}", p.meta);
    Ok(())
}

const LIBRARY: &str = include_str!("../../../resources/lean/KernelCompute.lean");
const HELP: &str = r#"Usage: theorem-os kernel-certificate (--input FILE | --json JSON) [--workspace LEAN_PROJECT [--replace]] [--print MODULE.lean]
Generates Lean modules whose `NAME.holds` is proved by `decide +kernel` over chunks; no native_decide, and the library uses only propext and Quot.sound.
Box claim: {"schema":"theorem-os.kernel-certificate.v1","claim":"box","name":"Cert.Box","check":"KernelCompute.intLe 0 (x*x - 2*x*y + 2*y*y)","variables":[{"name":"x","lo":-20,"hi":20},{"name":"y","lo":-20,"hi":20}],"modules":["Submission/Certificates/Part01.lean"]}
  proves ∀ x : Int, -20 ≤ x → x ≤ 20 → ∀ y : Int, ... → Cert.Box.check x y = true. Put the largest range first; chunks split it.
Witness claim: {"schema":"theorem-os.kernel-certificate.v1","claim":"witnesses","name":"Cert.Rep","check":"KernelCompute.intEq (a*a + b*b) n","variable":{"name":"n","lo":1,"hi":2},"witnesses":["a","b"],"rows":[[1,0],[1,1]],"modules":["Submission/Certificates/Part01.lean"]}
  proves ∀ n : Int, 1 ≤ n → n ≤ 2 → ∃ a b : Int, Cert.Rep.check n a b = true. Rows list witnesses for lo, lo+1, ..., hi in order.
`check` is one Bool line over Int variables; use KernelCompute.intLe/intLt/intEq, &&, ||, +, -, * and helpers. Optional `definitions` declare NAME.LOCAL helpers, `imports` adds pinned imports, `kernelModule` places the shared KernelCompute library in its own owned module (use the same kernelModule for every certificate in one project; two inline libraries collide; a bootstrapped Submission/Certificates/Kernel.lean already holds it), and pointsPerChunk (default 40000) or rowsPerChunk (default 500) sets chunk size.
With several modules the first holds shared definitions, the middle ones hold chunk theorems that can compile in parallel, and the last proves NAME.holds.
Integers may be JSON safe integers or decimal strings. Without --workspace the command only reports the plan; --print writes one module source to stdout.
Generated text is unchecked until Lean accepts it. Bridge NAME.check with KernelCompute.intLe_eq_true, intLt_eq_true, intEq_eq_true and Bool.and_eq_true.
Limits: {"inputBytes":64000000,"variables":8,"witnesses":8,"pointsPerChunk":250000,"rowsPerChunk":1000,"chunks":8192,"modules":64,"imports":32,"checkBytes":16000,"definitionsBytes":64000,"moduleBytes":16000000,"totalBytes":128000000}."#;
