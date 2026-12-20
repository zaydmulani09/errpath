mod explore;
mod report;
mod seccomp;
mod symbols;
mod sys;
mod tracer;
mod unwind;
mod workdir;

use explore::{Config, Nth, Persist};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::time::Duration;

const USAGE: &str = "errpath: fail every system call site of a program, one at a time

usage:
  errpath [options] [--] command [args...]
  errpath replay ID [--report FILE] [--rm]
  errpath show [--all] [--report FILE]

options:
  -C, --workdir DIR   directory copied fresh for every run (default: current directory)
      --stdin FILE    file fed to the program on stdin (default: /dev/null)
  -j, --jobs N        parallel runs (default: number of CPUs)
      --timeout SECS  a run that takes longer is a hang (default: 10x the clean run, at least 2s)
      --nth LIST      which occurrences of each call site to fail, e.g. 1,2,last (default: 1)
      --mode MODE     natural, once, persist or both (default: natural, EINTR and EAGAIN once,
                      other errors from that occurrence on)
      --only LIST     only these syscalls or families, e.g. write,fsync or mem
      --errno LIST    use these errnos for every call site instead of the built-in table
      --depth N       application stack frames that identify a call site (default: 6)
      --include-loader  also fail calls the dynamic loader makes before main
      --max-runs N    stop planning after N injections
      --debuginfod    fetch missing debug info with debuginfod-find for symbol names
      --check CMD     shell command run in the working copy after a run that exits 0 with
                      different bytes; if its output matches the clean run, the
                      difference is treated as harmless
      --ignore-stdout don't compare stdout with the clean run (for chatty tools)
  -o, --out DIR       where report.json and report.md are written (default: .errpath)
      --all           list every run, not only crashes, hangs and silent data loss
      --json          print the JSON report on stdout instead of the table
  -q, --quiet         no progress output

exit status: 0 no findings, 1 findings, 2 errpath itself failed
";

fn die(msg: &str) -> ! {
    eprintln!("errpath: {}", msg);
    exit(2)
}

fn take(args: &[String], i: &mut usize, name: &str) -> String {
    *i += 1;
    match args.get(*i) {
        Some(v) => v.clone(),
        None => die(&format!("{} needs a value", name)),
    }
}

fn parse_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprint!("{}", USAGE);
        exit(2);
    }
    match args[0].as_str() {
        "replay" => replay_cmd(&args[1..]),
        "show" => show_cmd(&args[1..]),
        "-h" | "--help" | "help" => {
            print!("{}", USAGE);
        }
        "--version" | "-V" => println!("errpath {}", env!("CARGO_PKG_VERSION")),
        _ => run_cmd(&args),
    }
}

fn run_cmd(args: &[String]) {
    let cwd = std::env::current_dir().unwrap_or_else(|_| die("cannot read current directory"));
    let mut cfg = Config {
        cmd: Vec::new(),
        workdir: cwd.clone(),
        stdin: None,
        jobs: std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        timeout: None,
        nth: vec![Nth::Num(1)],
        persist: Persist::Natural,
        only: Vec::new(),
        only_nrs: Vec::new(),
        errnos: Vec::new(),
        depth: 6,
        include_loader: false,
        max_runs: None,
        debuginfod: false,
        quiet: false,
        out: PathBuf::from(".errpath"),
        check: None,
        ignore_stdout: false,
    };
    let mut all = false;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--" => {
                cfg.cmd = args[i + 1..].to_vec();
                break;
            }
            "-C" | "--workdir" => {
                let d = PathBuf::from(take(args, &mut i, a));
                cfg.workdir = std::fs::canonicalize(&d)
                    .unwrap_or_else(|e| die(&format!("{}: {}", d.display(), e)));
            }
            "--stdin" => cfg.stdin = Some(PathBuf::from(take(args, &mut i, a))),
            "-j" | "--jobs" => {
                cfg.jobs = take(args, &mut i, a)
                    .parse()
                    .unwrap_or_else(|_| die("bad --jobs"))
            }
            "--timeout" => {
                let s: f64 = take(args, &mut i, a)
                    .parse()
                    .unwrap_or_else(|_| die("bad --timeout"));
                cfg.timeout = Some(Duration::from_secs_f64(s));
            }
            "--nth" => {
                cfg.nth = parse_list(&take(args, &mut i, a))
                    .iter()
                    .map(|x| {
                        if x == "last" {
                            Nth::Last
                        } else {
                            Nth::Num(x.parse().unwrap_or_else(|_| die("bad --nth")))
                        }
                    })
                    .collect()
            }
            "--mode" => {
                cfg.persist = match take(args, &mut i, a).as_str() {
                    "natural" => Persist::Natural,
                    "once" => Persist::Once,
                    "persist" => Persist::Always,
                    "both" => Persist::Both,
                    _ => die("--mode is natural, once, persist or both"),
                }
            }
            "--only" => {
                for x in parse_list(&take(args, &mut i, a)) {
                    if let Some(f) = sys::family_by_name(&x) {
                        cfg.only.push(f);
                    } else if let Some(n) = sys::syscall_by_name(&x) {
                        cfg.only_nrs.push(n);
                    } else {
                        die(&format!("unknown syscall or family: {}", x));
                    }
                }
            }
            "--errno" => {
                for x in parse_list(&take(args, &mut i, a)) {
                    cfg.errnos.push(
                        sys::errno_by_name(&x)
                            .unwrap_or_else(|| die(&format!("unknown errno: {}", x))),
                    );
                }
            }
            "--depth" => {
                cfg.depth = take(args, &mut i, a)
                    .parse()
                    .unwrap_or_else(|_| die("bad --depth"))
            }
            "--include-loader" => cfg.include_loader = true,
            "--check" => cfg.check = Some(take(args, &mut i, a)),
            "--ignore-stdout" => cfg.ignore_stdout = true,
            "--max-runs" => {
                cfg.max_runs = Some(
                    take(args, &mut i, a)
                        .parse()
                        .unwrap_or_else(|_| die("bad --max-runs")),
                )
            }
            "--debuginfod" => cfg.debuginfod = true,
            "-o" | "--out" => cfg.out = PathBuf::from(take(args, &mut i, a)),
            "--all" => all = true,
            "--json" => json = true,
            "-q" | "--quiet" => cfg.quiet = true,
            "-h" | "--help" => {
                print!("{}", USAGE);
                return;
            }
            _ if a.starts_with('-') => die(&format!("unknown option {}", a)),
            _ => {
                cfg.cmd = args[i..].to_vec();
                break;
            }
        }
        i += 1;
    }
    if cfg.cmd.is_empty() {
        die("no command given, try errpath --help");
    }
    let size = workdir::tree_size(&cfg.workdir, explore::SKIP, 1 << 30);
    if size > 512 << 20 {
        die(&format!(
            "{} holds more than 512 MB and is copied for every run; pick a smaller directory with -C",
            cfg.workdir.display()
        ));
    }
    let report = match explore::explore(&cfg) {
        Ok(r) => r,
        Err(e) => die(&e),
    };
    if let Err(e) = report::save(&report, &cfg.out) {
        die(&format!("writing report to {}: {}", cfg.out.display(), e));
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        report::print_table(&report, all);
        if !cfg.quiet {
            println!(
                "report: {}  reproduce one with: errpath replay ID",
                cfg.out.join("report.md").display()
            );
        }
    }
    let findings = report.runs.iter().any(|r| r.finding);
    exit(if findings { 1 } else { 0 });
}

fn report_path(args: &[String]) -> PathBuf {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--report" {
            return PathBuf::from(take(args, &mut i, "--report"));
        }
        i += 1;
    }
    PathBuf::from(".errpath/report.json")
}

fn show_cmd(args: &[String]) {
    let r = report::load(&report_path(args)).unwrap_or_else(|e| die(&e));
    report::print_table(&r, args.iter().any(|a| a == "--all"));
}

fn print_block(title: &str, data: &[u8]) {
    let s = String::from_utf8_lossy(data);
    let lines: Vec<&str> = s.lines().collect();
    if lines.is_empty() {
        println!("{}: (empty)", title);
        return;
    }
    println!("{}:", title);
    for l in lines.iter().take(20) {
        println!("  | {}", l);
    }
    if lines.len() > 20 {
        println!("  | ... {} more lines", lines.len() - 20);
    }
}

fn replay_cmd(args: &[String]) {
    let id: usize = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .and_then(|a| a.parse().ok())
        .unwrap_or_else(|| die("usage: errpath replay ID [--report FILE] [--rm]"));
    let path = report_path(args);
    let rm = args.iter().any(|a| a == "--rm");
    let r = report::load(&path).unwrap_or_else(|e| die(&e));
    let run = r
        .runs
        .iter()
        .find(|x| x.id == id)
        .unwrap_or_else(|| die(&format!("no run {} in {}", id, path.display())));
    let cfg = Config {
        cmd: r.command.clone(),
        workdir: PathBuf::from(&r.workdir),
        stdin: r.stdin.as_ref().map(PathBuf::from),
        jobs: 1,
        timeout: Some(Duration::from_millis(r.timeout_ms)),
        nth: vec![Nth::Num(1)],
        persist: Persist::Natural,
        only: Vec::new(),
        only_nrs: Vec::new(),
        errnos: Vec::new(),
        depth: r.depth,
        include_loader: r.include_loader,
        max_runs: None,
        debuginfod: false,
        quiet: true,
        out: PathBuf::from(".errpath"),
        check: r.check.clone(),
        ignore_stdout: r.ignore_stdout,
    };
    if !Path::new(&cfg.workdir).is_dir() {
        die(&format!(
            "working directory {} is gone",
            cfg.workdir.display()
        ));
    }
    let runner = explore::Runner::new(&cfg).unwrap_or_else(|e| die(&e));
    let later = if run.persistent {
        " and every later one"
    } else {
        ""
    };
    let on = run
        .target
        .as_ref()
        .map(|t| format!(" on {}", t))
        .unwrap_or_default();
    println!(
        "replay {}: {}{} fails with {} at {}",
        id, run.syscall, on, run.errno, run.site.call_site
    );
    println!("  occurrence {} of {}{}", run.occurrence, run.of, later);
    println!("  command: {}", r.command.join(" "));
    let mut base =
        explore::baseline(&runner, &[run.family], cfg.check.as_deref()).unwrap_or_else(|e| {
            runner.cleanup();
            die(&e)
        });
    base.ignore_stdout = cfg.ignore_stdout;
    let timeout = Duration::from_millis(r.timeout_ms);
    let cap = runner
        .run(tracer::Mode::Inject(run.injection.clone()), timeout, false)
        .unwrap_or_else(|e| {
            runner.cleanup();
            die(&e)
        });
    let mut v = explore::classify(&base, &run.injection, &cap, timeout, cfg.check.as_deref());
    if v.outcome == "crash" {
        if let Some(cf) = &cap.result.crash_frames {
            let mut sym = symbols::Symbolizer::new(false);
            v.detail = format!(
                "{} {}",
                v.detail,
                explore::crash_where(&mut sym, cf, &runner.program.to_string_lossy())
            );
        }
    }
    println!();
    print_block("program stdout", &cap.stdout);
    print_block("program stderr", &cap.stderr);
    println!();
    println!("exit status: {}", v.exit.trim_start_matches("exit "));
    println!("failures injected: {}", cap.result.injected);
    println!("outcome: {}  {}", v.outcome, v.detail);
    for c in &v.changes {
        println!("  {}", c);
    }
    if rm {
        runner.cleanup();
    } else {
        let keep =
            std::env::temp_dir().join(format!("errpath-replay-{}-{}", id, std::process::id()));
        let _ = std::fs::remove_dir_all(&keep);
        if std::fs::rename(&cap.root, &keep).is_ok() {
            println!("working copy after the run: {}", keep.display());
        }
        runner.cleanup();
    }
    if v.outcome != run.outcome {
        println!(
            "note: the recorded outcome was {}, this run gave {}",
            run.outcome, v.outcome
        );
    }
}
