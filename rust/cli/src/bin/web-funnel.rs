//! Aggregate workbench account milestones without printing account identities.
use chrono::{DateTime, NaiveDate};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env, fs,
    io::ErrorKind,
    path::Path,
    process::{Command, ExitCode},
};

const USAGE: &str = "Usage: web-funnel --data DIR [--applications N] [--github] [--json]";
const STAGES: [(&str, &str); 5] = [
    ("applied", "申请内测"),
    ("allowlisted", "加入白名单"),
    ("logged_in", "首次登录"),
    ("submitted", "首次提交运行"),
    ("accepted", "首次通过验收"),
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    email: Option<String>,
    username: Option<String>,
    created_at: Option<String>,
    first_login_at: Option<String>,
    first_run_at: Option<String>,
    first_accepted_at: Option<String>,
}

fn accounts(dir: &Path) -> Result<Vec<Account>, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("Cannot list workbench accounts: {e}")),
    };
    let mut result = vec![];
    for e in entries {
        let file = e.map_err(|e| e.to_string())?;
        let name = file.file_name();
        let Some(stem) = name.to_str().and_then(|s| s.strip_suffix(".json")) else {
            continue;
        };
        if stem.len() != 64
            || !stem
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            continue;
        }
        let bytes = match fs::read(file.path()) {
            Ok(v) => v,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Cannot read workbench account: {e}")),
        };
        if let Some(account) = serde_json::from_slice::<Option<Account>>(&bytes)
            .map_err(|_| "Invalid workbench account record.")?
        {
            result.push(account);
        }
    }
    Ok(result)
}

fn timestamp(s: Option<&str>) -> Option<i64> {
    let s = s?;
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.timestamp_millis())
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|t| t.and_utc().timestamp_millis())
        })
}

fn hours(a: Option<&str>, b: &str) -> f64 {
    match (timestamp(a), timestamp(Some(b))) {
        (Some(a), Some(b)) => (b - a) as f64 / 3_600_000.0,
        _ => f64::NAN,
    }
}

fn tenth(n: f64) -> f64 {
    let n = n * 10.0;
    let lower = n.floor();
    (if n - lower >= 0.5 { lower + 1.0 } else { lower }) / 10.0
}
fn median(mut xs: Vec<f64>) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = xs.len() / 2;
    Some(tenth(if xs.len().is_multiple_of(2) {
        (xs[mid - 1] + xs[mid]) / 2.0
    } else {
        xs[mid]
    }))
}
fn js_json(n: f64) -> Value {
    if !n.is_finite() {
        return Value::Null;
    }
    serde_json::from_str(ryu_js::Buffer::new().format_finite(n)).unwrap()
}
struct Funnel {
    steps: Vec<(usize, f64, Option<f64>)>,
    login_to_run: Option<f64>,
    run_to_accepted: Option<f64>,
}
impl Funnel {
    fn json(&self) -> Value {
        let mut times = json!({});
        if let Some(t) = self.login_to_run {
            times["loginToRun"] = js_json(t);
        }
        if let Some(t) = self.run_to_accepted {
            times["runToAccepted"] = js_json(t);
        }
        let steps: Vec<_> = self
            .steps
            .iter()
            .map(|&(i, n, p)| {
                let mut step = json!({"step":STAGES[i].0, "count":js_json(n)});
                if let Some(p) = p {
                    step["ofPrevious"] = js_json(p);
                }
                step
            })
            .collect();
        json!({"steps":steps, "medianHours":times})
    }
    fn text(&self) -> String {
        let number = |n| ryu_js::Buffer::new().format(n).to_owned();
        let mut lines: Vec<_> = self
            .steps
            .iter()
            .map(|&(i, n, p)| {
                let label = STAGES[i].1;
                format!(
                    "{}{} {:>5}{}",
                    label,
                    "　".repeat(8 - label.encode_utf16().count()),
                    number(n),
                    p.map(|p| format!("  {}%", number(p))).unwrap_or_default()
                )
            })
            .collect();
        if let Some(t) = self.login_to_run {
            lines.push(format!("登录到首次提交（中位数） {} 小时", number(t)));
        }
        if let Some(t) = self.run_to_accepted {
            lines.push(format!("首次提交到首次通过（中位数） {} 小时", number(t)));
        }
        lines.join("\n")
    }
}

fn funnel(accounts: Vec<Account>, mut admitted: HashSet<String>, applied: Option<f64>) -> Funnel {
    let mut logged = 0;
    let mut submission = vec![];
    let mut acceptance = vec![];
    for a in accounts {
        if let Some(id) = a.username.as_ref().or(a.email.as_ref()) {
            admitted.insert(id.to_owned());
        }
        let present = |s: &String| !s.is_empty();
        if a.username.as_ref().is_some_and(present)
            && !a.first_login_at.as_ref().is_some_and(present)
        {
            continue;
        }
        logged += 1;
        if let Some(first) = a.first_run_at.as_ref().filter(|s| !s.is_empty()) {
            submission.push(hours(
                a.first_login_at.as_deref().or(a.created_at.as_deref()),
                first,
            ));
            if let Some(accepted) = a.first_accepted_at.as_ref().filter(|s| !s.is_empty()) {
                acceptance.push(hours(Some(first), accepted));
            }
        }
    }
    let counts = [
        applied,
        Some(admitted.len() as f64),
        Some(logged as f64),
        Some(submission.len() as f64),
        Some(acceptance.len() as f64),
    ];
    let steps = counts
        .iter()
        .enumerate()
        .filter_map(|(i, &n)| {
            let n = n?;
            let p = i
                .checked_sub(1)
                .and_then(|j| counts[j])
                .filter(|p| *p != 0.0)
                .map(|p| {
                    let ratio = n / p * 1000.0;
                    ratio.round() / 10.0
                });
            Some((i, n, p))
        })
        .collect();
    Funnel {
        steps,
        login_to_run: median(submission),
        run_to_accepted: median(acceptance),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let has = |key| args.iter().any(|s| s == key);
    let value = |key| {
        args.iter()
            .position(|s| s == key)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if has("--help") || has("-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let root = value("--data")
        .or_else(|| env::var("THEOREMOS_WEB_DATA_ROOT").ok())
        .filter(|s| !s.is_empty())
        .ok_or("Pass --data <THEOREMOS_WEB_DATA_ROOT>.")?;
    let mut applied = value("--applications")
        .map(|s| {
            (if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
                s.parse::<f64>().ok()
            } else {
                None
            })
            .ok_or("--applications takes a whole number.")
        })
        .transpose()?;
    if has("--github") {
        let output = Command::new("gh")
            .args([
                "issue",
                "list",
                "--repo",
                "HuggingMath/TheoremOS",
                "--label",
                "early-access",
                "--state",
                "all",
                "--limit",
                "1000",
                "--json",
                "number",
            ])
            .output()
            .map_err(|e| format!("gh issue list: {e}"))?;
        if !output.status.success() {
            return Err("gh issue list failed.".into());
        }
        let issues: Vec<serde::de::IgnoredAny> =
            serde_json::from_slice(&output.stdout).map_err(|_| "Invalid gh issue list.")?;
        applied = Some(applied.unwrap_or(0.0) + issues.len() as f64);
    }
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    let dir = root.join("accounts");
    let default_file = root.join("allowlist.txt");
    if !dir.exists() && !default_file.exists() {
        return Err(format!(
            "No workbench accounts or allowlist under {}.",
            root.display()
        ));
    }
    let mut allowlist = HashSet::new();
    for source in ["THEOREMOS_WEB_ALLOWLIST", "THEOREMOS_WEB_ADMINS"] {
        allowlist.extend(
            env::var(source)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase),
        );
    }
    let allowlist_file = env::var_os("THEOREMOS_WEB_ALLOWLIST_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or(default_file);
    if allowlist_file.exists() {
        let lines = fs::read_to_string(allowlist_file)
            .map_err(|e| format!("Cannot read allowlist: {e}"))?;
        allowlist.extend(
            lines
                .lines()
                .map(|l| l.split('#').next().unwrap().trim())
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase),
        );
    }
    let report = funnel(accounts(&dir)?, allowlist, applied);
    if has("--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&report.json()).map_err(|e| e.to_string())?
        );
    } else {
        println!("{}", report.text());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
