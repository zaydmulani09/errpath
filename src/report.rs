use crate::symbols::SiteView;
use crate::sys::Family;
use crate::tracer::Injection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: usize,
    pub outcome: String,
    pub finding: bool,
    pub syscall: String,
    pub family: Family,
    pub errno: String,
    pub occurrence: u64,
    pub of: u64,
    pub persistent: bool,
    pub detail: String,
    pub exit: String,
    pub injected: u64,
    pub changes: Vec<String>,
    pub stderr_tail: String,
    pub site: SiteView,
    pub injection: Injection,
    pub replay: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BaselineInfo {
    pub exit: String,
    pub duration_ms: u64,
    pub sites: usize,
    pub calls: u64,
    pub nondeterministic: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub tool: String,
    pub command: Vec<String>,
    pub program: String,
    pub workdir: String,
    pub stdin: Option<String>,
    pub timeout_ms: u64,
    pub depth: usize,
    pub include_loader: bool,
    pub baseline: BaselineInfo,
    pub counts: BTreeMap<String, usize>,
    pub runs: Vec<RunRecord>,
}

pub fn rank(outcome: &str) -> u8 {
    match outcome {
        "crash" => 0,
        "hang" => 1,
        "silent" => 2,
        "lost-input" => 3,
        "error" => 4,
        "ok" => 5,
        "not-reached" => 6,
        _ => 7,
    }
}

fn color(outcome: &str, on: bool) -> String {
    if !on {
        return outcome.to_string();
    }
    let c = match outcome {
        "crash" => "1;31",
        "hang" => "1;35",
        "silent" | "lost-input" => "1;33",
        "error" => "32",
        "ok" => "36",
        _ => "2",
    };
    format!("\x1b[{}m{}\x1b[0m", c, outcome)
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n.saturating_sub(3)).collect();
        format!("{}...", t)
    }
}

fn pad(s: &str, visible: usize, width: usize) -> String {
    let mut out = s.to_string();
    for _ in visible..width {
        out.push(' ');
    }
    out
}

pub fn print_table(r: &Report, all: bool) {
    let tty = std::io::stdout().is_terminal() || std::env::var_os("ERRPATH_COLOR").is_some();
    let rows: Vec<&RunRecord> = r.runs.iter().filter(|x| all || x.finding).collect();
    if rows.is_empty() {
        println!("no crashes, hangs or silent data loss found");
    } else {
        let w_site = rows
            .iter()
            .map(|x| cut(&x.site.call_site, 44).chars().count())
            .max()
            .unwrap_or(9)
            .max(9);
        println!(
            "{:>3}  {:<11} {:<10} {:<7} {:<12} {}  {}",
            "ID",
            "OUTCOME",
            "SYSCALL",
            "ERRNO",
            "VIA",
            pad("CALL SITE", 9, w_site),
            "WHAT HAPPENED"
        );
        for x in rows {
            let site = cut(&x.site.call_site, 44);
            let via = if x.site.via == x.syscall { "-".to_string() } else { cut(&x.site.via, 12) };
            println!(
                "{:>3}  {} {:<10} {:<7} {:<12} {}  {}",
                x.id,
                pad(&color(&x.outcome, tty), x.outcome.len(), 11),
                cut(&x.syscall, 10),
                x.errno,
                via,
                pad(&site, site.chars().count(), w_site),
                cut(&x.detail, 70)
            );
        }
    }
    let order = ["crash", "hang", "silent", "lost-input", "error", "ok", "not-reached", "failed"];
    let mut parts = Vec::new();
    for o in order {
        if let Some(n) = r.counts.get(o) {
            parts.push(format!("{} {}", n, o));
        }
    }
    println!();
    println!(
        "{} call sites, {} runs: {}",
        r.baseline.sites,
        r.runs.len(),
        parts.join(", ")
    );
}

pub fn markdown(r: &Report) -> String {
    let mut s = String::new();
    s.push_str("# errpath report\n\n");
    s.push_str(&format!("Command: `{}`\n\n", r.command.join(" ")));
    s.push_str(&format!(
        "Baseline: {}, {} ms, {} call sites, {} traced calls\n\n",
        r.baseline.exit, r.baseline.duration_ms, r.baseline.sites, r.baseline.calls
    ));
    if !r.baseline.nondeterministic.is_empty() {
        s.push_str(&format!(
            "Ignored because they differ between two clean runs: {}\n\n",
            r.baseline.nondeterministic.join(", ")
        ));
    }
    let mut parts = Vec::new();
    for (k, v) in &r.counts {
        parts.push(format!("{} {}", v, k));
    }
    s.push_str(&format!("Runs: {} ({})\n\n", r.runs.len(), parts.join(", ")));
    s.push_str("| ID | Outcome | Syscall | Errno | Via | Call site | What happened | Replay |\n");
    s.push_str("|---:|---|---|---|---|---|---|---|\n");
    for x in r.runs.iter().filter(|x| x.finding) {
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} | `{}` | {} | `{}` |\n",
            x.id,
            x.outcome,
            x.syscall,
            x.errno,
            x.site.via,
            x.site.call_site.replace('|', "\\|"),
            x.detail.replace('|', "\\|"),
            x.replay
        ));
    }
    s.push_str("\n## Stacks\n\n");
    for x in r.runs.iter().filter(|x| x.finding) {
        s.push_str(&format!(
            "### {} {} {} ({}), occurrence {} of {}{}\n\n```\n",
            x.id,
            x.outcome,
            x.syscall,
            x.errno,
            x.occurrence,
            x.of,
            if x.persistent { ", persistent" } else { "" }
        ));
        for f in &x.site.frames {
            let name = f.symbol.clone().unwrap_or_default();
            let loc = f.location.clone().unwrap_or_default();
            s.push_str(&format!(
                "{}+{} {} {}\n",
                crate::unwind::base_name(&f.module),
                f.offset,
                name,
                loc
            ));
        }
        s.push_str("```\n\n");
        for c in &x.changes {
            s.push_str(&format!("- {}\n", c));
        }
        if !x.changes.is_empty() {
            s.push('\n');
        }
    }
    s
}

pub fn save(r: &Report, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(r).unwrap())?;
    std::fs::write(dir.join("report.md"), markdown(r))?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Report, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {}", path.display(), e))
}
