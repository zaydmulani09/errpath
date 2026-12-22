use crate::seccomp::trace_filter;
use crate::sys::{self, Family};
use crate::unwind::{is_loader, is_runtime, Frame, Space};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Injection {
    pub key: u64,
    pub family: Family,
    pub errno: i32,
    pub nth: u64,
    pub persist: bool,
}

#[derive(Clone)]
pub enum Mode {
    Record(Vec<Family>),
    Inject(Injection),
}

pub struct Spec {
    pub path: CString,
    pub argv: Vec<CString>,
    pub envp: Vec<CString>,
    pub cwd: CString,
    pub stdin: CString,
    pub stdout: CString,
    pub stderr: CString,
    pub timeout: Duration,
    pub depth: usize,
    pub include_loader: bool,
    pub mode: Mode,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Site {
    pub key: u64,
    pub family: Option<Family>,
    pub nrs: Vec<i64>,
    pub count: u64,
    pub frames: Vec<Frame>,
    pub writable_close: bool,
    pub order: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Exit {
    Code(i32),
    Signal(i32),
    Timeout,
    Failed(String),
}

#[derive(Debug, Default)]
pub struct RunResult {
    pub exit: Option<Exit>,
    pub duration: Duration,
    pub crashes: Vec<(i32, String)>,
    pub sites: HashMap<u64, Site>,
    pub calls: u64,
    pub seen: u64,
    pub injected: u64,
    pub injected_nr: Option<i64>,
    pub injected_frames: Option<Vec<Frame>>,
    pub clean_skips: u64,
    pub injected_target: Option<String>,
    pub injected_size: Option<u64>,
    pub crash_frames: Option<Vec<Frame>>,
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

pub fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

pub fn site_key(family: Family, frames: &[Frame], depth: usize) -> (u64, bool) {
    let known: Vec<&Frame> = frames.iter().filter(|f| f.module != "?").collect();
    let loader = match known.first() {
        Some(f) if is_loader(&f.module) => !known
            .iter()
            .any(|f| is_runtime(&f.module) && !is_loader(&f.module)),
        _ => false,
    };
    let app: Vec<&Frame> = known
        .iter()
        .copied()
        .filter(|f| !is_runtime(&f.module))
        .take(depth)
        .collect();
    let src: Vec<&Frame> = if app.is_empty() {
        known.into_iter().take(depth).collect()
    } else {
        app
    };
    let mut h = fnv(FNV_OFFSET, sys::info(family).name.as_bytes());
    for f in src {
        h = fnv(h, f.module.as_bytes());
        h = fnv(h, &f.offset.to_le_bytes());
    }
    (h, loader)
}

fn fd_writable(pid: i32, fd: u64) -> bool {
    let text = std::fs::read_to_string(format!("/proc/{}/fdinfo/{}", pid, fd)).unwrap_or_default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("flags:") {
            if let Ok(f) = u64::from_str_radix(v.trim(), 8) {
                let acc = f & 3;
                return acc == 1 || acc == 2;
            }
        }
    }
    false
}

fn target(p: i32, nr: i64, regs: &libc::user_regs_struct) -> (Option<String>, Option<u64>) {
    if sys::fd_arg(nr) {
        let fd = regs.rdi as i64;
        let link = std::fs::read_link(format!("/proc/{}/fd/{}", p, fd))
            .map(|l| l.to_string_lossy().to_string())
            .ok();
        let size = std::fs::metadata(format!("/proc/{}/fd/{}", p, fd))
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len());
        return (link, size);
    }
    if let Some(i) = sys::path_arg(nr) {
        let addr = [regs.rdi, regs.rsi, regs.rdx][i];
        let mut mem = crate::unwind::Mem::new(p);
        let mut bytes = Vec::new();
        for k in 0..4096u64 {
            match mem.byte(addr + k) {
                Some(0) | None => break,
                Some(b) => bytes.push(b),
            }
        }
        if !bytes.is_empty() {
            return (Some(String::from_utf8_lossy(&bytes).to_string()), None);
        }
    }
    (None, None)
}

fn read_tgid(pid: i32) -> i32 {
    let text = std::fs::read_to_string(format!("/proc/{}/status", pid)).unwrap_or_default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Tgid:") {
            if let Ok(t) = v.trim().parse() {
                return t;
            }
        }
    }
    pid
}

fn comm(pid: i32) -> String {
    std::fs::read_to_string(format!("/proc/{}/comm", pid))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

// glibc and musl declare ptrace's request argument with different signs.
#[cfg(target_env = "musl")]
type PtraceRequest = libc::c_int;
#[cfg(not(target_env = "musl"))]
type PtraceRequest = libc::c_uint;

unsafe fn pt(req: PtraceRequest, pid: i32, addr: usize, data: usize) -> libc::c_long {
    libc::ptrace(
        req,
        pid,
        addr as *mut libc::c_void,
        data as *mut libc::c_void,
    )
}

fn getregs(pid: i32) -> Option<libc::user_regs_struct> {
    let mut r: libc::user_regs_struct = unsafe { std::mem::zeroed() };
    let rc = unsafe { pt(libc::PTRACE_GETREGS, pid, 0, &mut r as *mut _ as usize) };
    if rc < 0 {
        None
    } else {
        Some(r)
    }
}

fn setregs(pid: i32, r: &libc::user_regs_struct) {
    unsafe {
        pt(libc::PTRACE_SETREGS, pid, 0, r as *const _ as usize);
    }
}

fn cont(pid: i32, sig: i32) {
    unsafe {
        pt(libc::PTRACE_CONT, pid, 0, sig as usize);
    }
}

fn family_nrs(fams: &[Family]) -> Vec<i64> {
    fams.iter()
        .flat_map(|f| sys::info(*f).syscalls.iter().map(|s| s.0))
        .collect()
}

struct Watchdog {
    state: Arc<(Mutex<bool>, Condvar)>,
    fired: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Watchdog {
    fn start(timeout: Duration, pids: Arc<Mutex<Vec<i32>>>) -> Self {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let fired = Arc::new(AtomicBool::new(false));
        let (s2, f2, p2) = (state.clone(), fired.clone(), pids);
        let handle = std::thread::spawn(move || {
            let deadline = Instant::now() + timeout;
            let (lock, cv) = &*s2;
            let mut done = lock.lock().unwrap();
            while !*done {
                let now = Instant::now();
                if now >= deadline {
                    f2.store(true, Ordering::SeqCst);
                    for p in p2.lock().unwrap().iter() {
                        unsafe {
                            libc::kill(*p, libc::SIGKILL);
                        }
                    }
                    if let Some(first) = p2.lock().unwrap().first() {
                        unsafe {
                            libc::kill(-*first, libc::SIGKILL);
                        }
                    }
                    break;
                }
                done = cv.wait_timeout(done, deadline - now).unwrap().0;
            }
        });
        Watchdog {
            state,
            fired,
            handle: Some(handle),
        }
    }

    fn finish(&mut self) -> bool {
        {
            let (lock, cv) = &*self.state;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.fired.load(Ordering::SeqCst)
    }
}

pub fn run(spec: &Spec) -> RunResult {
    let mut res = RunResult::default();
    let families = match &spec.mode {
        Mode::Record(f) => f.clone(),
        Mode::Inject(i) if i.family == Family::Close => {
            vec![Family::Close, Family::Write, Family::Sync]
        }
        Mode::Inject(i) => vec![i.family],
    };
    let filter = trace_filter(&family_nrs(&families));
    let prog = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_ptr() as *mut libc::sock_filter,
    };
    let mut argv: Vec<*const libc::c_char> = spec.argv.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    let mut envp: Vec<*const libc::c_char> = spec.envp.iter().map(|a| a.as_ptr()).collect();
    envp.push(std::ptr::null());
    let start = Instant::now();
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        res.exit = Some(Exit::Failed("fork failed".into()));
        return res;
    }
    if pid == 0 {
        unsafe {
            libc::setpgid(0, 0);
            let fd0 = libc::open(spec.stdin.as_ptr(), libc::O_RDONLY);
            let fd1 = libc::open(
                spec.stdout.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                0o644,
            );
            let fd2 = libc::open(
                spec.stderr.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                0o644,
            );
            if fd0 < 0 || fd1 < 0 || fd2 < 0 {
                libc::_exit(126);
            }
            libc::dup2(fd0, 0);
            libc::dup2(fd1, 1);
            libc::dup2(fd2, 2);
            libc::syscall(libc::SYS_close_range, 3u32, !0u32, 0u32);
            if libc::chdir(spec.cwd.as_ptr()) != 0 {
                libc::_exit(126);
            }
            let rl = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &rl);
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            if pt(libc::PTRACE_TRACEME, 0, 0, 0) < 0 {
                libc::_exit(125);
            }
            libc::raise(libc::SIGSTOP);
            if libc::prctl(libc::PR_SET_SECCOMP, 2, &prog as *const _ as usize) != 0 {
                libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
                if libc::prctl(libc::PR_SET_SECCOMP, 2, &prog as *const _ as usize) != 0 {
                    libc::_exit(124);
                }
            }
            libc::execve(spec.path.as_ptr(), argv.as_ptr(), envp.as_ptr());
            libc::_exit(127);
        }
    }
    let mut status = 0;
    let w = unsafe { libc::waitpid(pid, &mut status, libc::__WALL) };
    if w != pid || !libc::WIFSTOPPED(status) {
        res.exit = Some(Exit::Failed("child did not stop for tracing".into()));
        return res;
    }
    let opts = libc::PTRACE_O_TRACESECCOMP
        | libc::PTRACE_O_TRACEFORK
        | libc::PTRACE_O_TRACEVFORK
        | libc::PTRACE_O_TRACECLONE
        | libc::PTRACE_O_TRACEEXEC
        | libc::PTRACE_O_TRACESYSGOOD
        | libc::PTRACE_O_EXITKILL;
    unsafe {
        pt(libc::PTRACE_SETOPTIONS, pid, 0, opts as usize);
    }
    let pids = Arc::new(Mutex::new(vec![pid]));
    let mut dog = Watchdog::start(spec.timeout, pids.clone());
    cont(pid, 0);

    let mut known: HashSet<i32> = HashSet::from([pid]);
    let mut awaiting: HashSet<i32> = HashSet::new();
    let mut tgids: HashMap<i32, i32> = HashMap::from([(pid, pid)]);
    let mut spaces: HashMap<i32, Space> = HashMap::new();
    let mut pending: HashMap<i32, (Option<i64>, Option<u64>)> = HashMap::new();
    let mut dirty: HashSet<(i32, u64)> = HashSet::new();
    let mut crash_comm: HashMap<i32, String> = HashMap::new();
    let mut started = false;
    let mut main_done = false;

    loop {
        let mut st = 0;
        let p = unsafe { libc::waitpid(-1, &mut st, libc::__WALL | libc::__WNOTHREAD) };
        if p < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            break;
        }
        if libc::WIFEXITED(st) || libc::WIFSIGNALED(st) {
            known.remove(&p);
            if libc::WIFSIGNALED(st) {
                let sig = libc::WTERMSIG(st);
                if sys::crash_signal(sig) {
                    let name = crash_comm.remove(&p).unwrap_or_default();
                    res.crashes.push((sig, name));
                }
            }
            if p == pid {
                res.duration = start.elapsed();
                res.exit = Some(if libc::WIFEXITED(st) {
                    Exit::Code(libc::WEXITSTATUS(st))
                } else {
                    Exit::Signal(libc::WTERMSIG(st))
                });
                main_done = true;
                for k in known.iter() {
                    unsafe {
                        libc::kill(*k, libc::SIGKILL);
                    }
                }
            }
            continue;
        }
        if !libc::WIFSTOPPED(st) {
            continue;
        }
        let sig = libc::WSTOPSIG(st);
        let event = (st >> 16) & 0xff;
        if !known.contains(&p) {
            known.insert(p);
            pids.lock().unwrap().push(p);
            if main_done {
                unsafe {
                    libc::kill(p, libc::SIGKILL);
                }
            }
            if sig == libc::SIGSTOP && event == 0 {
                cont(p, 0);
                continue;
            }
        }
        if event == libc::PTRACE_EVENT_FORK
            || event == libc::PTRACE_EVENT_VFORK
            || event == libc::PTRACE_EVENT_CLONE
        {
            let mut msg: libc::c_ulong = 0;
            unsafe {
                pt(libc::PTRACE_GETEVENTMSG, p, 0, &mut msg as *mut _ as usize);
            }
            let child = msg as i32;
            if child > 0 {
                let parent_tgid = *tgids.get(&p).unwrap_or(&p);
                let t = if event == libc::PTRACE_EVENT_CLONE {
                    let t = read_tgid(child);
                    if t == child || t == parent_tgid {
                        t
                    } else {
                        child
                    }
                } else {
                    child
                };
                tgids.insert(child, t);
                if !known.contains(&child) {
                    known.insert(child);
                    awaiting.insert(child);
                    pids.lock().unwrap().push(child);
                }
            }
            cont(p, 0);
            continue;
        }
        if event == libc::PTRACE_EVENT_EXEC {
            let t = *tgids.get(&p).unwrap_or(&p);
            spaces.remove(&t);
            spaces.remove(&p);
            tgids.insert(p, p);
            started = true;
            cont(p, 0);
            continue;
        }
        if event == libc::PTRACE_EVENT_SECCOMP {
            if started {
                handle_syscall(
                    spec,
                    p,
                    &mut tgids,
                    &mut spaces,
                    &mut pending,
                    &mut dirty,
                    &mut res,
                );
            } else {
                cont(p, 0);
            }
            continue;
        }
        if event != 0 {
            cont(p, 0);
            continue;
        }
        if sig == (libc::SIGTRAP | 0x80) {
            if let Some((rax, rdi)) = pending.remove(&p) {
                if let Some(mut r) = getregs(p) {
                    if let Some(v) = rax {
                        r.rax = v as u64;
                    }
                    if let Some(v) = rdi {
                        r.rdi = v;
                    }
                    setregs(p, &r);
                }
            }
            cont(p, 0);
            continue;
        }
        if sig == libc::SIGSTOP && awaiting.remove(&p) {
            cont(p, 0);
            continue;
        }
        if matches!(
            sig,
            libc::SIGSTOP | libc::SIGTSTP | libc::SIGTTIN | libc::SIGTTOU
        ) {
            cont(p, 0);
            continue;
        }
        if sys::crash_signal(sig) {
            crash_comm.insert(p, comm(p));
            if res.crash_frames.is_none() && started {
                if let Some(r) = getregs(p) {
                    let t = *tgids.entry(p).or_insert_with(|| read_tgid(p));
                    let space = spaces.entry(t).or_default();
                    res.crash_frames = Some(space.stack_at_fault(p, r.rip, r.rsp, r.rbp));
                }
            }
        }
        cont(p, sig);
    }
    let fired = dog.finish();
    if res.duration.is_zero() {
        res.duration = start.elapsed();
    }
    if fired && (!main_done || res.exit == Some(Exit::Signal(libc::SIGKILL))) {
        res.exit = Some(Exit::Timeout);
    }
    if res.exit.is_none() {
        res.exit = Some(Exit::Failed("lost track of the program".into()));
    }
    res
}

fn handle_syscall(
    spec: &Spec,
    p: i32,
    tgids: &mut HashMap<i32, i32>,
    spaces: &mut HashMap<i32, Space>,
    pending: &mut HashMap<i32, (Option<i64>, Option<u64>)>,
    dirty: &mut HashSet<(i32, u64)>,
    res: &mut RunResult,
) {
    let Some(mut regs) = getregs(p) else {
        cont(p, 0);
        return;
    };
    let nr = regs.orig_rax as i64;
    let Some(fam) = sys::family_of(nr) else {
        cont(p, 0);
        return;
    };
    let t = *tgids.entry(p).or_insert_with(|| read_tgid(p));
    if let Mode::Inject(inj) = &spec.mode {
        if inj.family == Family::Close && fam != Family::Close {
            if fam == Family::Write {
                dirty.insert((t, regs.rdi));
            } else if fam == Family::Sync && nr != libc::SYS_msync {
                dirty.remove(&(t, regs.rdi));
            }
            cont(p, 0);
            return;
        }
    }
    let was_dirty = fam == Family::Close && dirty.remove(&(t, regs.rdi));
    let space = spaces.entry(t).or_default();
    let frames = space.stack(p, regs.rip, regs.rsp, regs.rbp);
    let (key, loader) = site_key(fam, &frames, spec.depth);
    if loader && !spec.include_loader {
        cont(p, 0);
        return;
    }
    match &spec.mode {
        Mode::Record(_) => {
            res.calls += 1;
            let order = res.calls;
            let site = res.sites.entry(key).or_insert_with(|| Site {
                key,
                family: Some(fam),
                nrs: Vec::new(),
                count: 0,
                frames: frames.clone(),
                writable_close: false,
                order,
            });
            site.count += 1;
            if !site.nrs.contains(&nr) {
                site.nrs.push(nr);
            }
            if fam == Family::Close && !site.writable_close && fd_writable(p, regs.rdi) {
                site.writable_close = true;
            }
            cont(p, 0);
        }
        Mode::Inject(inj) => {
            if key != inj.key {
                cont(p, 0);
                return;
            }
            res.seen += 1;
            let fire = if inj.persist {
                res.seen >= inj.nth
            } else {
                res.seen == inj.nth
            };
            if !fire {
                cont(p, 0);
                return;
            }
            if fam == Family::Close && !was_dirty {
                res.clean_skips += 1;
                cont(p, 0);
                return;
            }
            res.injected += 1;
            if res.injected_frames.is_none() {
                res.injected_frames = Some(frames);
                res.injected_nr = Some(nr);
                let (t, size) = target(p, nr, &regs);
                res.injected_target = t;
                res.injected_size = size;
            }
            if nr == libc::SYS_brk {
                pending.insert(p, (None, Some(regs.rdi)));
                regs.rdi = 0;
                setregs(p, &regs);
                unsafe {
                    pt(libc::PTRACE_SYSCALL, p, 0, 0);
                }
            } else if fam == Family::Close {
                pending.insert(p, (Some(-(inj.errno as i64)), None));
                unsafe {
                    pt(libc::PTRACE_SYSCALL, p, 0, 0);
                }
            } else {
                regs.orig_rax = u64::MAX;
                regs.rax = (-(inj.errno as i64)) as u64;
                setregs(p, &regs);
                cont(p, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(m: &str, o: u64) -> Frame {
        Frame {
            module: m.into(),
            offset: o,
            scanned: false,
        }
    }

    #[test]
    fn keys_ignore_libc_frames_and_spot_loader_calls() {
        let a = vec![
            f("/usr/lib/libc.so.6", 10),
            f("/bin/app", 100),
            f("/usr/lib/libc.so.6", 5),
        ];
        let b = vec![
            f("/usr/lib/libc.so.6", 99),
            f("/bin/app", 100),
            f("/usr/lib/libc.so.6", 5),
        ];
        let c = vec![f("/usr/lib/libc.so.6", 10), f("/bin/app", 200)];
        assert_eq!(
            site_key(Family::Write, &a, 6),
            site_key(Family::Write, &b, 6)
        );
        assert_ne!(
            site_key(Family::Write, &a, 6).0,
            site_key(Family::Write, &c, 6).0
        );
        assert_ne!(
            site_key(Family::Write, &a, 6).0,
            site_key(Family::Read, &a, 6).0
        );
        let l = vec![f("/usr/lib/ld-linux-x86-64.so.2", 1), f("/bin/app", 7)];
        assert!(site_key(Family::Mem, &l, 6).1);
        let d = vec![
            f("/usr/lib/ld-linux-x86-64.so.2", 1),
            f("/usr/lib/libc.so.6", 3),
            f("/bin/app", 7),
        ];
        assert!(!site_key(Family::Mem, &d, 6).1);
    }
}
