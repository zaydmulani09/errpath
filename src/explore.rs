use crate::report::{rank, BaselineInfo, Report, RunRecord};
use crate::symbols::Symbolizer;
use crate::sys::{self, Family};
use crate::tracer::{self, Exit, Injection, Mode, RunResult, Site, Spec};
use crate::workdir::{self, Kind, Tree};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::CString;
use std::io::{IsTerminal, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nth {
    Num(u64),
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Persist {
    Natural,
    Once,
    Always,
    Both,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub cmd: Vec<String>,
    pub workdir: PathBuf,
    pub stdin: Option<PathBuf>,
    pub jobs: usize,
    pub timeout: Option<Duration>,
    pub nth: Vec<Nth>,
    pub persist: Persist,
    pub only: Vec<Family>,
    pub only_nrs: Vec<i64>,
    pub errnos: Vec<i32>,
    pub depth: usize,
    pub include_loader: bool,
    pub max_runs: Option<usize>,
    pub debuginfod: bool,
    pub quiet: bool,
    pub out: PathBuf,
}

pub const SKIP: &[&str] = &[".errpath"];

pub struct Runner {
    pub program: CString,
    pub argv: Vec<CString>,
    pub envp: Vec<CString>,
    pub workdir: PathBuf,
    pub stdin: Option<PathBuf>,
    pub tmp: PathBuf,
    pub depth: usize,
    pub include_loader: bool,
    counter: AtomicUsize,
}

pub struct Capture {
    pub result: RunResult,
    pub before: Option<Tree>,
    pub tree: Tree,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub dir: PathBuf,
    pub root: PathBuf,
}

pub fn resolve_program(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return std::fs::canonicalize(&p).ok();
    }
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    for d in path.split(':') {
        let p = Path::new(d).join(name);
        if let Ok(m) = std::fs::metadata(&p) {
            use std::os::unix::fs::PermissionsExt;
            if m.is_file() && m.permissions().mode() & 0o111 != 0 {
                return Some(p);
            }
        }
    }
    None
}

fn cstr(p: &Path) -> CString {
    CString::new(p.as_os_str().as_bytes()).unwrap()
}

impl Runner {
    pub fn new(cfg: &Config) -> Result<Runner, String> {
        let first = cfg.cmd.first().ok_or("no command given")?;
        let prog = if first.contains('/') {
            let p = cfg.workdir.join(first);
            if p.exists() {
                std::fs::canonicalize(p).map_err(|e| e.to_string())?
            } else {
                resolve_program(first).ok_or(format!("{}: not found", first))?
            }
        } else {
            resolve_program(first).ok_or(format!("{}: command not found", first))?
        };
        let argv = cfg
            .cmd
            .iter()
            .map(|a| CString::new(a.as_bytes()).map_err(|_| "argument contains a NUL byte".to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let envp = std::env::vars_os()
            .filter_map(|(k, v)| {
                let mut b = k.as_bytes().to_vec();
                b.push(b'=');
                b.extend_from_slice(v.as_bytes());
                CString::new(b).ok()
            })
            .collect();
        let tmp = std::env::temp_dir().join(format!("errpath-{}-{}", std::process::id(), nanos()));
        std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {}", tmp.display(), e))?;
        Ok(Runner {
            program: cstr(&prog),
            argv,
            envp,
            workdir: cfg.workdir.clone(),
            stdin: cfg.stdin.clone(),
            tmp,
            depth: cfg.depth,
            include_loader: cfg.include_loader,
            counter: AtomicUsize::new(0),
        })
    }

    pub fn run(&self, mode: Mode, timeout: Duration, snapshot_before: bool) -> Result<Capture, String> {
        let n = self.counter.fetch_add(1, Ordering::SeqCst);
        let dir = self.tmp.join(format!("r{:05}", n));
        let root = dir.join("w");
        workdir::copy_tree(&self.workdir, &root, SKIP).map_err(|e| format!("copying {}: {}", self.workdir.display(), e))?;
        let before = if snapshot_before { Some(workdir::snapshot(&root)) } else { None };
        let stdin = match &self.stdin {
            Some(p) if p.is_absolute() => p.clone(),
            Some(p) => root.join(p),
            None => PathBuf::from("/dev/null"),
        };
        let spec = Spec {
            path: self.program.clone(),
            argv: self.argv.clone(),
            envp: self.envp.clone(),
            cwd: cstr(&root),
            stdin: cstr(&stdin),
            stdout: cstr(&dir.join("stdout")),
            stderr: cstr(&dir.join("stderr")),
            timeout,
            depth: self.depth,
            include_loader: self.include_loader,
            mode,
        };
        let result = tracer::run(&spec);
        let tree = workdir::snapshot(&root);
        let stdout = std::fs::read(dir.join("stdout")).unwrap_or_default();
        let stderr = std::fs::read(dir.join("stderr")).unwrap_or_default();
        Ok(Capture {
            result,
            before,
            tree,
            stdout,
            stderr,
            dir,
            root,
        })
    }

    pub fn cleanup_run(&self, c: &Capture) {
        let _ = std::fs::remove_dir_all(&c.dir);
    }

    pub fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() % 1_000_000)
        .unwrap_or(0)
}

pub struct Baseline {
    pub exit: Exit,
    pub duration: Duration,
    pub initial: Tree,
    pub tree: Tree,
    pub data: HashMap<String, Arc<Vec<u8>>>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub noise: HashSet<String>,
    pub stdout_noisy: bool,
    pub sites: HashMap<u64, Site>,
    pub calls: u64,
}

pub fn exit_text(e: &Exit) -> String {
    match e {
        Exit::Code(c) => format!("exit {}", c),
        Exit::Signal(s) => format!("killed by {}", sys::signal_name(*s)),
        Exit::Timeout => "timed out".into(),
        Exit::Failed(m) => format!("could not run: {}", m),
    }
}

pub fn baseline(runner: &Runner, families: &[Family]) -> Result<Baseline, String> {
    let limit = Duration::from_secs(300);
    let a = runner.run(Mode::Record(families.to_vec()), limit, true)?;
    let ea = a.result.exit.clone().unwrap_or(Exit::Failed("no status".into()));
    match &ea {
        Exit::Failed(m) => {
            runner.cleanup_run(&a);
            return Err(format!("the program could not be started under tracing: {}", m));
        }
        Exit::Timeout => {
            runner.cleanup_run(&a);
            return Err("the program did not finish within 300 seconds on a clean run".into());
        }
        _ => {}
    }
    let data = workdir::keep_contents(&a.root, &a.tree, 256 << 20);
    runner.cleanup_run(&a);
    let b = runner.run(Mode::Record(families.to_vec()), limit, false)?;
    runner.cleanup_run(&b);
    let noise = workdir::tree_noise(&a.tree, &b.tree);
    let stdout_noisy = a.stdout != b.stdout;
    let mut sites = a.result.sites.clone();
    for (k, s) in b.result.sites.iter() {
        sites.entry(*k).or_insert_with(|| s.clone());
    }
    Ok(Baseline {
        exit: ea,
        duration: a.result.duration.max(b.result.duration),
        initial: a.before.clone().unwrap_or_default(),
        tree: a.tree.clone(),
        data,
        stdout: a.stdout.clone(),
        stderr: a.stderr.clone(),
        noise,
        stdout_noisy,
        sites,
        calls: a.result.calls,
    })
}

pub struct Verdict {
    pub outcome: &'static str,
    pub detail: String,
    pub changes: Vec<String>,
    pub exit: String,
}

fn last_line(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    s.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

pub fn classify(base: &Baseline, inj: &Injection, cap: &Capture, timeout: Duration) -> Verdict {
    let r = &cap.result;
    let exit = r.exit.clone().unwrap_or(Exit::Failed("no status".into()));
    let exit_s = exit_text(&exit);
    let mk = |o: &'static str, d: String, c: Vec<String>| Verdict {
        outcome: o,
        detail: d,
        changes: c,
        exit: exit_s.clone(),
    };
    if let Exit::Failed(m) = &exit {
        return mk("failed", m.clone(), vec![]);
    }
    if r.injected == 0 && !matches!(exit, Exit::Timeout) {
        return mk("not-reached", "the call site was not reached in this run".into(), vec![]);
    }
    if exit == Exit::Timeout {
        return mk(
            "hang",
            format!("still running after {:.1}s, killed", timeout.as_secs_f64()),
            vec![],
        );
    }
    if let Some((sig, name)) = r.crashes.first() {
        let who = if name.is_empty() { String::new() } else { format!(" in {}", name) };
        return mk("crash", format!("{}{}", sys::signal_name(*sig), who), vec![]);
    }
    if let Exit::Signal(s) = exit {
        if sys::crash_signal(s) {
            return mk("crash", sys::signal_name(s), vec![]);
        }
        return mk("error", format!("killed by {}", sys::signal_name(s)), vec![]);
    }
    let code = if let Exit::Code(c) = exit { c } else { 0 };
    let base_code = if let Exit::Code(c) = base.exit { c } else { 0 };
    let mut changes = workdir::diff_trees(&base.tree, &base.data, &cap.tree, &cap.root, &base.noise);
    if !base.stdout_noisy && cap.stdout != base.stdout {
        changes.insert(
            0,
            workdir::describe_change(
                "stdout",
                Some(&base.stdout),
                base.stdout.len() as u64,
                Some(&cap.stdout),
                cap.stdout.len() as u64,
            ),
        );
    }
    let warned = !cap.stderr.is_empty() && cap.stderr != base.stderr;
    let warn = if warned {
        format!(" (stderr: {})", last_line(&cap.stderr))
    } else {
        String::new()
    };
    let syscall = r.injected_nr.map(sys::syscall_name).unwrap_or_default();
    if code == 0 || code == base_code {
        if !changes.is_empty() {
            let more = if changes.len() > 1 {
                format!(" (+{} more)", changes.len() - 1)
            } else {
                String::new()
            };
            return mk(
                "silent",
                format!("exit {}, {}{}{}", code, changes[0], more, warn),
                changes,
            );
        }
        if code == 0 && matches!(inj.family, Family::Sync | Family::Close) {
            return mk(
                "silent",
                format!(
                    "{} returned {}, program still exited 0{}",
                    syscall,
                    sys::errno_name(inj.errno),
                    warn
                ),
                changes,
            );
        }
        return mk("ok", format!("exit {}, output identical", code), changes);
    }
    let mut lost = Vec::new();
    for (p, e) in &base.initial {
        if e.kind != Kind::File || base.noise.contains(p) {
            continue;
        }
        if base.tree.get(p) == Some(e) && cap.tree.get(p) != Some(e) {
            lost.push(match cap.tree.get(p) {
                None => format!("input {} deleted", p),
                Some(_) => format!("input {} modified", p),
            });
        }
    }
    let msg = last_line(&cap.stderr);
    if !lost.is_empty() {
        return mk(
            "lost-input",
            format!("exit {}, {}{}", code, lost[0], if msg.is_empty() { String::new() } else { format!(" ({})", msg) }),
            lost,
        );
    }
    let detail = if msg.is_empty() {
        format!("exit {}, no message", code)
    } else {
        format!("exit {}: {}", code, msg)
    };
    mk("error", detail, changes)
}

pub struct Plan {
    pub inj: Injection,
    pub site: u64,
    pub count: u64,
}

pub fn plan(cfg: &Config, sites: &HashMap<u64, Site>) -> Vec<Plan> {
    let mut list: Vec<&Site> = sites.values().collect();
    list.sort_by_key(|s| s.order);
    let mut out = Vec::new();
    for s in list {
        let Some(fam) = s.family else { continue };
        if fam == Family::Close && !s.writable_close {
            continue;
        }
        if !cfg.only.is_empty() || !cfg.only_nrs.is_empty() {
            let ok = cfg.only.contains(&fam) || s.nrs.iter().any(|n| cfg.only_nrs.contains(n));
            if !ok {
                continue;
            }
        }
        let errnos: Vec<i32> = if cfg.errnos.is_empty() {
            sys::info(fam).errnos.to_vec()
        } else {
            cfg.errnos.clone()
        };
        let mut nths: Vec<u64> = cfg
            .nth
            .iter()
            .map(|n| match n {
                Nth::Num(k) => *k,
                Nth::Last => s.count,
            })
            .filter(|k| *k >= 1 && *k <= s.count)
            .collect();
        nths.sort();
        nths.dedup();
        for e in errnos {
            let modes: Vec<bool> = match cfg.persist {
                Persist::Natural => vec![!sys::transient(e)],
                Persist::Once => vec![false],
                Persist::Always => vec![true],
                Persist::Both => vec![false, true],
            };
            for &n in &nths {
                for &p in &modes {
                    out.push(Plan {
                        inj: Injection {
                            key: s.key,
                            family: fam,
                            errno: e,
                            nth: n,
                            persist: p,
                        },
                        site: s.key,
                        count: s.count,
                    });
                }
            }
        }
    }
    if let Some(m) = cfg.max_runs {
        out.truncate(m);
    }
    out
}

pub fn default_timeout(base: &Baseline) -> Duration {
    let t = base.duration * 10 + Duration::from_millis(1000);
    t.max(Duration::from_millis(2000))
}

pub fn families_for(cfg: &Config) -> Vec<Family> {
    if cfg.only.is_empty() && cfg.only_nrs.is_empty() {
        return sys::FAMILIES.iter().map(|f| f.family).collect();
    }
    let mut v = cfg.only.clone();
    for n in &cfg.only_nrs {
        if let Some(f) = sys::family_of(*n) {
            if !v.contains(&f) {
                v.push(f);
            }
        }
    }
    v
}

struct Done {
    verdict: Verdict,
    injected: u64,
    nr: Option<i64>,
    frames: Option<Vec<crate::unwind::Frame>>,
    crash: Option<Vec<crate::unwind::Frame>>,
    stderr: String,
}

pub fn crash_where(sym: &mut Symbolizer, frames: &[crate::unwind::Frame], prog: &str) -> String {
    let v = sym.view(frames, "", prog);
    match v.frames.first() {
        Some(f) => {
            let first = crate::symbols::frame_text(f, prog);
            if v.call_site != first && !v.call_site.is_empty() && v.call_site != "?" {
                format!("{} from {}", first, v.call_site)
            } else {
                first
            }
        }
        None => "?".to_string(),
    }
}

pub fn explore(cfg: &Config) -> Result<Report, String> {
    let runner = Runner::new(cfg)?;
    let res = explore_with(cfg, &runner);
    runner.cleanup();
    res
}

fn progress(cfg: &Config, msg: &str) {
    if cfg.quiet {
        return;
    }
    let mut e = std::io::stderr();
    if e.is_terminal() {
        let _ = write!(e, "\r\x1b[K{}", msg);
    } else {
        let _ = writeln!(e, "{}", msg);
    }
    let _ = e.flush();
}

fn explore_with(cfg: &Config, runner: &Runner) -> Result<Report, String> {
    let families = families_for(cfg);
    progress(cfg, "recording clean runs...");
    let base = baseline(runner, &families)?;
    let timeout = cfg.timeout.unwrap_or_else(|| default_timeout(&base));
    let plans = plan(cfg, &base.sites);
    let total = plans.len();
    let interactive = std::io::stderr().is_terminal();
    progress(
        cfg,
        &format!(
            "{} call sites, {} failure injections, {} workers",
            base.sites.len(),
            total,
            cfg.jobs
        ),
    );
    if !interactive && !cfg.quiet {
        eprintln!();
    }
    let next = AtomicUsize::new(0);
    let finished = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<Done>>> = (0..total).map(|_| Mutex::new(None)).collect();
    let errors: Mutex<Vec<String>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..cfg.jobs.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= total {
                    break;
                }
                let p = &plans[i];
                match runner.run(Mode::Inject(p.inj.clone()), timeout, false) {
                    Ok(cap) => {
                        let verdict = classify(&base, &p.inj, &cap, timeout);
                        let done = Done {
                            verdict,
                            injected: cap.result.injected,
                            nr: cap.result.injected_nr,
                            frames: cap.result.injected_frames.clone(),
                            crash: cap.result.crash_frames.clone(),
                            stderr: tail(&cap.stderr, 400),
                        };
                        runner.cleanup_run(&cap);
                        *results[i].lock().unwrap() = Some(done);
                    }
                    Err(e) => errors.lock().unwrap().push(e),
                }
                let f = finished.fetch_add(1, Ordering::SeqCst) + 1;
                if interactive {
                    progress(cfg, &format!("injecting failures: {}/{}", f, total));
                }
            });
        }
    });
    if interactive && !cfg.quiet {
        eprint!("\r\x1b[K");
    }
    if let Some(e) = errors.lock().unwrap().first() {
        return Err(e.clone());
    }
    let mut sym = Symbolizer::new(cfg.debuginfod);
    let prog = runner.program.to_string_lossy().to_string();
    let mut runs = Vec::new();
    for (i, p) in plans.iter().enumerate() {
        let Some(d) = results[i].lock().unwrap().take() else { continue };
        let site = &base.sites[&p.site];
        let nr = d.nr.unwrap_or(site.nrs[0]);
        let syscall = sys::syscall_name(nr);
        let frames = d.frames.clone().unwrap_or_else(|| site.frames.clone());
        let view = sym.view(&frames, &syscall, &prog);
        let mut detail = d.verdict.detail;
        if d.verdict.outcome == "crash" {
            if let Some(cf) = &d.crash {
                detail = format!("{} at {}", detail, crash_where(&mut sym, cf, &prog));
            }
        }
        let finding = matches!(d.verdict.outcome, "crash" | "hang" | "silent" | "lost-input");
        runs.push(RunRecord {
            id: 0,
            outcome: d.verdict.outcome.to_string(),
            finding,
            syscall,
            family: p.inj.family,
            errno: sys::errno_name(p.inj.errno),
            occurrence: p.inj.nth,
            of: p.count,
            persistent: p.inj.persist,
            detail,
            exit: d.verdict.exit,
            injected: d.injected,
            changes: d.verdict.changes,
            stderr_tail: d.stderr,
            site: view,
            injection: p.inj.clone(),
            replay: String::new(),
        });
    }
    runs.sort_by(|a, b| {
        (rank(&a.outcome), a.site.call_site.clone(), a.syscall.clone(), a.errno.clone(), a.occurrence)
            .cmp(&(rank(&b.outcome), b.site.call_site.clone(), b.syscall.clone(), b.errno.clone(), b.occurrence))
    });
    let default_out = Path::new(".errpath");
    for (i, r) in runs.iter_mut().enumerate() {
        r.id = i + 1;
        r.replay = if cfg.out == default_out {
            format!("errpath replay {}", r.id)
        } else {
            format!("errpath replay {} --report {}", r.id, cfg.out.join("report.json").display())
        };
    }
    let mut counts = BTreeMap::new();
    for r in &runs {
        *counts.entry(r.outcome.clone()).or_insert(0) += 1;
    }
    let mut nondet: Vec<String> = base.noise.iter().cloned().collect();
    nondet.sort();
    if base.stdout_noisy {
        nondet.insert(0, "stdout".into());
    }
    Ok(Report {
        tool: format!("errpath {}", env!("CARGO_PKG_VERSION")),
        command: cfg.cmd.clone(),
        program: runner.program.to_string_lossy().to_string(),
        workdir: cfg.workdir.display().to_string(),
        stdin: cfg.stdin.as_ref().map(|p| p.display().to_string()),
        timeout_ms: timeout.as_millis() as u64,
        depth: cfg.depth,
        include_loader: cfg.include_loader,
        baseline: BaselineInfo {
            exit: exit_text(&base.exit),
            duration_ms: base.duration.as_millis() as u64,
            sites: base.sites.len(),
            calls: base.calls,
            nondeterministic: nondet,
        },
        counts,
        runs,
    })
}

pub fn tail(b: &[u8], n: usize) -> String {
    let s = String::from_utf8_lossy(b);
    let start = s.len().saturating_sub(n);
    let mut i = start;
    while !s.is_char_boundary(i) {
        i += 1;
    }
    s[i..].to_string()
}
