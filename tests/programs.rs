use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

fn tmp() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("errpath-tests")
}

fn unique(name: &str) -> String {
    format!(
        "{}-{}-{}",
        name,
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    )
}

fn compiler() -> String {
    std::env::var("CC").unwrap_or_else(|_| "cc".to_string())
}

fn build(name: &str) -> PathBuf {
    let dir = tmp().join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/progs")
        .join(format!("{}.c", name));
    let out = dir.join(unique(name));
    let st = Command::new(compiler())
        .args(["-O1", "-g", "-w", "-o"])
        .arg(&out)
        .arg(&src)
        .status()
        .expect("C compiler");
    assert!(st.success(), "compiling {}", name);
    out
}

fn workdir(name: &str) -> PathBuf {
    let w = tmp().join(format!("work-{}", unique(name)));
    let _ = std::fs::remove_dir_all(&w);
    std::fs::create_dir_all(&w).unwrap();
    let mut data = String::new();
    for i in 0..400 {
        data.push_str(&format!("line {} of the input file\n", i));
    }
    std::fs::write(w.join("input.txt"), data).unwrap();
    w
}

fn explore(name: &str) -> (Value, PathBuf) {
    let bin = build(name);
    let w = workdir(name);
    let out = tmp().join(format!("report-{}", unique(name)));
    let o = Command::new(env!("CARGO_BIN_EXE_errpath"))
        .arg("-q")
        .arg("--json")
        .arg("-C")
        .arg(&w)
        .arg("-o")
        .arg(&out)
        .arg("--")
        .arg(&bin)
        .output()
        .unwrap();
    let code = o.status.code().unwrap_or(-1);
    assert!(
        code == 0 || code == 1,
        "errpath failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let v: Value = serde_json::from_slice(&o.stdout).expect("json report");
    (v, out.join("report.json"))
}

fn findings(v: &Value) -> BTreeSet<String> {
    v["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["finding"].as_bool().unwrap())
        .map(|r| r["outcome"].as_str().unwrap().to_string())
        .collect()
}

fn runs<'a>(v: &'a Value, outcome: &str) -> Vec<&'a Value> {
    v["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["outcome"] == outcome)
        .collect()
}

fn set(xs: &[&str]) -> BTreeSet<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

#[test]
fn ignored_write_result_is_silent_data_loss() {
    let (v, _) = explore("trunc_write");
    assert_eq!(findings(&v), set(&["silent"]));
    let silent = runs(&v, "silent");
    assert_eq!(silent.len(), 2);
    for r in silent {
        assert_eq!(r["syscall"], "write");
        assert_eq!(r["exit"], "exit 0");
        let changes: Vec<&str> = r["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap())
            .collect();
        assert!(
            changes.contains(&"out.txt: truncated 8192 -> 0 bytes"),
            "{:?}",
            changes
        );
    }
    assert!(runs(&v, "error").iter().any(|r| r["syscall"] == "close"));
}

#[test]
fn ignored_fsync_failure_is_silent() {
    let (v, _) = explore("ignore_fsync");
    assert_eq!(findings(&v), set(&["silent"]));
    let silent = runs(&v, "silent");
    assert_eq!(silent.len(), 1);
    assert_eq!(silent[0]["syscall"], "fsync");
    assert_eq!(silent[0]["errno"], "EIO");
}

#[test]
fn unchecked_malloc_crashes() {
    let (v, _) = explore("malloc_null");
    assert_eq!(findings(&v), set(&["crash"]));
    let crash = runs(&v, "crash");
    assert_eq!(crash.len(), 1);
    assert_eq!(crash[0]["family"], "mem");
    let d = crash[0]["detail"].as_str().unwrap();
    assert!(d.starts_with("SIGSEGV"), "{}", d);
    assert!(d.contains("malloc_null.c:22"), "{}", d);
    assert!(runs(&v, "error").iter().any(|r| r["family"] == "mem"));
}

#[test]
fn retry_loop_on_any_error_hangs() {
    let (v, _) = explore("retry_hang");
    assert_eq!(findings(&v), set(&["hang"]));
    let hang = runs(&v, "hang");
    assert_eq!(hang.len(), 1);
    assert_eq!(hang[0]["syscall"], "read");
    assert_eq!(hang[0]["errno"], "EIO");
    assert!(runs(&v, "ok")
        .iter()
        .any(|r| r["syscall"] == "read" && r["errno"] == "EINTR"));
}

#[test]
fn careful_program_has_no_findings() {
    let (v, _) = explore("correct");
    assert_eq!(findings(&v), BTreeSet::new());
    for r in v["runs"].as_array().unwrap() {
        let o = r["outcome"].as_str().unwrap();
        assert!(o == "error" || o == "ok", "{} {}", o, r["detail"]);
    }
    assert!(runs(&v, "error").len() >= 10);
}

#[test]
fn replay_reproduces_the_truncated_file() {
    let (v, report) = explore("trunc_write");
    let id = runs(&v, "silent")[0]["id"].as_u64().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_errpath"))
        .arg("replay")
        .arg(id.to_string())
        .arg("--report")
        .arg(&report)
        .arg("--rm")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(text.contains("exit status: 0"), "{}", text);
    assert!(text.contains("outcome: silent"), "{}", text);
    assert!(
        text.contains("out.txt: truncated 8192 -> 0 bytes"),
        "{}",
        text
    );
}

#[test]
fn stdio_program_loses_data_at_fclose() {
    let (v, _) = explore("notes");
    assert!(findings(&v).contains("silent"));
    assert!(runs(&v, "silent")
        .iter()
        .any(|r| r["site"]["via"] == "fclose" && r["syscall"] == "write"));
}

#[test]
fn deleting_input_before_writing_output_loses_it() {
    let (v, _) = explore("move_first");
    assert_eq!(findings(&v), set(&["lost-input"]));
    let lost = runs(&v, "lost-input");
    assert!(lost.iter().any(|r| r["syscall"] == "write"));
    assert!(lost.iter().any(|r| r["syscall"] == "openat"));
    for r in lost {
        assert!(
            r["detail"]
                .as_str()
                .unwrap()
                .contains("input input.txt deleted"),
            "{}",
            r["detail"]
        );
    }
}
