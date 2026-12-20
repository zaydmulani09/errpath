use framehop::x86_64::{CacheX86_64, UnwindRegsX86_64, UnwinderX86_64};
use framehop::{ExplicitModuleSectionInfo, Module, Unwinder};
use object::{Object, ObjectSection, ObjectSegment};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Hash, Debug)]
pub struct Frame {
    pub module: String,
    pub offset: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scanned: bool,
}

pub struct ElfInfo {
    segments: Vec<(u64, u64, u64)>,
    text_svma: Option<Range<u64>>,
    text: Option<Arc<[u8]>>,
    eh_frame_svma: Option<Range<u64>>,
    eh_frame: Option<Arc<[u8]>>,
    eh_frame_hdr_svma: Option<Range<u64>>,
    eh_frame_hdr: Option<Arc<[u8]>>,
    got_svma: Option<Range<u64>>,
}

fn elf_cache() -> &'static Mutex<HashMap<String, Option<Arc<ElfInfo>>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<Arc<ElfInfo>>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn load_elf(path: &str) -> Option<Arc<ElfInfo>> {
    if let Some(v) = elf_cache().lock().unwrap().get(path) {
        return v.clone();
    }
    let v = parse_elf(path).map(Arc::new);
    elf_cache()
        .lock()
        .unwrap()
        .insert(path.to_string(), v.clone());
    v
}

fn parse_elf(path: &str) -> Option<ElfInfo> {
    let data = std::fs::read(path).ok()?;
    let file = object::File::parse(&*data).ok()?;
    let sec = |name: &str| -> (Option<Range<u64>>, Option<Arc<[u8]>>) {
        match file.section_by_name(name) {
            Some(s) => (
                Some(s.address()..s.address() + s.size()),
                s.data().ok().map(Arc::<[u8]>::from),
            ),
            None => (None, None),
        }
    };
    let (text_svma, text) = sec(".text");
    let (eh_frame_svma, eh_frame) = sec(".eh_frame");
    let (eh_frame_hdr_svma, eh_frame_hdr) = sec(".eh_frame_hdr");
    let (got_svma, _) = sec(".got");
    let segments = file
        .segments()
        .map(|s| {
            let (off, size) = s.file_range();
            (off, s.address(), size)
        })
        .collect();
    Some(ElfInfo {
        segments,
        text_svma,
        text,
        eh_frame_svma,
        eh_frame,
        eh_frame_hdr_svma,
        eh_frame_hdr,
        got_svma,
    })
}

pub fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn is_loader(path: &str) -> bool {
    let b = base_name(path);
    b.starts_with("ld-linux") || b.starts_with("ld-musl") || b.starts_with("ld.so")
}

pub fn is_runtime(path: &str) -> bool {
    let b = base_name(path);
    is_loader(path)
        || b.starts_with("libc.so")
        || b.starts_with("libc-")
        || b.starts_with("libc.musl")
        || b.starts_with("libpthread")
        || b.starts_with("libdl.")
        || b.starts_with("librt.")
        || b.starts_with("libm.so")
        || b.starts_with("libstdc++")
        || b.starts_with("libgcc_s")
        || b == "[vdso]"
}

struct Mapped {
    start: u64,
    end: u64,
    path: Arc<str>,
    bias: u64,
    exec: Vec<Range<u64>>,
}

pub struct Space {
    unwinder: UnwinderX86_64<Arc<[u8]>>,
    cache: CacheX86_64,
    mods: Vec<Mapped>,
    known: HashSet<String>,
}

pub struct Mem {
    pid: i32,
    pages: HashMap<u64, Option<Box<[u8; 4096]>>>,
}

impl Mem {
    pub fn new(pid: i32) -> Self {
        Mem {
            pid,
            pages: HashMap::new(),
        }
    }

    fn page(&mut self, base: u64) -> Option<&[u8; 4096]> {
        let pid = self.pid;
        self.pages
            .entry(base)
            .or_insert_with(|| {
                let mut buf = Box::new([0u8; 4096]);
                let local = libc::iovec {
                    iov_base: buf.as_mut_ptr() as *mut libc::c_void,
                    iov_len: 4096,
                };
                let remote = libc::iovec {
                    iov_base: base as *mut libc::c_void,
                    iov_len: 4096,
                };
                let n = unsafe { libc::process_vm_readv(pid, &local, 1, &remote, 1, 0) };
                if n == 4096 {
                    Some(buf)
                } else {
                    None
                }
            })
            .as_deref()
    }

    pub fn byte(&mut self, addr: u64) -> Option<u8> {
        let base = addr & !4095;
        self.page(base).map(|p| p[(addr - base) as usize])
    }

    pub fn u64(&mut self, addr: u64) -> Option<u64> {
        let base = addr & !4095;
        let off = (addr - base) as usize;
        if off + 8 <= 4096 {
            let p = self.page(base)?;
            return Some(u64::from_le_bytes(p[off..off + 8].try_into().unwrap()));
        }
        let mut b = [0u8; 8];
        for (i, x) in b.iter_mut().enumerate() {
            *x = self.byte(addr + i as u64)?;
        }
        Some(u64::from_le_bytes(b))
    }
}

struct MapLine {
    start: u64,
    end: u64,
    exec: bool,
    offset: u64,
    path: String,
}

fn read_maps(pid: i32) -> Vec<MapLine> {
    let text = std::fs::read_to_string(format!("/proc/{}/maps", pid)).unwrap_or_default();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(6, ' ');
        let range = parts.next().unwrap_or("");
        let perms = parts.next().unwrap_or("");
        let offset = parts.next().unwrap_or("0");
        parts.next();
        parts.next();
        let path = parts.next().unwrap_or("").trim_start().to_string();
        let (s, e) = match range.split_once('-') {
            Some(x) => x,
            None => continue,
        };
        let (Ok(start), Ok(end), Ok(offset)) = (
            u64::from_str_radix(s, 16),
            u64::from_str_radix(e, 16),
            u64::from_str_radix(offset, 16),
        ) else {
            continue;
        };
        out.push(MapLine {
            start,
            end,
            exec: perms.contains('x'),
            offset,
            path,
        });
    }
    out
}

impl Default for Space {
    fn default() -> Self {
        Self::new()
    }
}

impl Space {
    pub fn new() -> Self {
        Space {
            unwinder: Unwinder::new(),
            cache: CacheX86_64::new(),
            mods: Vec::new(),
            known: HashSet::new(),
        }
    }

    fn refresh(&mut self, pid: i32) {
        let lines = read_maps(pid);
        let mut by_path: HashMap<&str, Vec<&MapLine>> = HashMap::new();
        let mut order: Vec<&str> = Vec::new();
        for l in &lines {
            let p = l.path.as_str();
            if !(p.starts_with('/') || p == "[vdso]") {
                continue;
            }
            if !by_path.contains_key(p) {
                order.push(p);
            }
            by_path.entry(p).or_default().push(l);
        }
        for p in order {
            if self.known.contains(p) {
                continue;
            }
            let ls = &by_path[p];
            let start = ls.iter().map(|l| l.start).min().unwrap();
            let end = ls.iter().map(|l| l.end).max().unwrap();
            let exec: Vec<Range<u64>> = ls
                .iter()
                .filter(|l| l.exec)
                .map(|l| l.start..l.end)
                .collect();
            if exec.is_empty() {
                continue;
            }
            self.known.insert(p.to_string());
            let elf = if p.starts_with('/') {
                load_elf(p)
            } else {
                None
            };
            let mut bias = start;
            if let Some(info) = &elf {
                'outer: for l in ls.iter() {
                    for &(off, vaddr, size) in &info.segments {
                        if l.offset >= off && l.offset < off + size.max(1) {
                            bias = l.start.wrapping_sub(vaddr + (l.offset - off));
                            break 'outer;
                        }
                    }
                }
                let si = ExplicitModuleSectionInfo {
                    base_svma: 0,
                    text_svma: info.text_svma.clone(),
                    text: info.text.clone(),
                    eh_frame_svma: info.eh_frame_svma.clone(),
                    eh_frame: info.eh_frame.clone(),
                    eh_frame_hdr_svma: info.eh_frame_hdr_svma.clone(),
                    eh_frame_hdr: info.eh_frame_hdr.clone(),
                    got_svma: info.got_svma.clone(),
                    ..Default::default()
                };
                self.unwinder
                    .add_module(Module::new(p.to_string(), start..end, bias, si));
            }
            self.mods.push(Mapped {
                start,
                end,
                path: Arc::from(p),
                bias,
                exec,
            });
        }
        self.mods.sort_by_key(|m| m.start);
    }

    fn lookup(&self, addr: u64) -> Option<&Mapped> {
        let i = self
            .mods
            .partition_point(|m| m.start <= addr)
            .checked_sub(1)?;
        let m = &self.mods[i];
        if addr < m.end {
            Some(m)
        } else {
            None
        }
    }

    fn in_exec(&self, addr: u64) -> bool {
        self.lookup(addr)
            .map(|m| m.exec.iter().any(|r| r.contains(&addr)))
            .unwrap_or(false)
    }

    pub fn stack(&mut self, pid: i32, rip: u64, rsp: u64, rbp: u64) -> Vec<Frame> {
        if self.lookup(rip).is_none() {
            self.refresh(pid);
        }
        let mut mem = Mem::new(pid);
        let mut addrs = self.walk(&mut mem, rip, rsp, rbp);
        if addrs.iter().any(|a| self.lookup(*a).is_none()) {
            let before = self.mods.len();
            self.refresh(pid);
            if self.mods.len() != before {
                addrs = self.walk(&mut mem, rip, rsp, rbp);
            }
        }
        let mut frames: Vec<Frame> = addrs.iter().map(|a| self.frame(*a, false)).collect();
        while frames.len() > 1 && frames.last().map(|f| f.module == "?").unwrap_or(false) {
            frames.pop();
        }
        if !frames
            .iter()
            .any(|f| !is_runtime(&f.module) && f.module != "?")
        {
            for a in self.scan(&mut mem, rsp) {
                frames.push(self.frame(a, true));
            }
        }
        frames
    }

    pub fn stack_at_fault(&mut self, pid: i32, rip: u64, rsp: u64, rbp: u64) -> Vec<Frame> {
        let mut f = self.stack(pid, rip, rsp, rbp);
        f.truncate(16);
        f
    }

    fn frame(&self, a: u64, scanned: bool) -> Frame {
        match self.lookup(a) {
            Some(m) => Frame {
                module: m.path.to_string(),
                offset: a.wrapping_sub(m.bias),
                scanned,
            },
            None => Frame {
                module: "?".to_string(),
                offset: a,
                scanned,
            },
        }
    }

    fn walk(&mut self, mem: &mut Mem, rip: u64, rsp: u64, rbp: u64) -> Vec<u64> {
        let regs = UnwindRegsX86_64::new(rip, rsp, rbp);
        let mut read = |a: u64| mem.u64(a).ok_or(());
        let mut it = self
            .unwinder
            .iter_frames(rip, regs, &mut self.cache, &mut read);
        let mut out = Vec::new();
        while let Ok(Some(fa)) = it.next() {
            out.push(fa.address());
            if out.len() >= 64 {
                break;
            }
        }
        out
    }

    fn scan(&self, mem: &mut Mem, rsp: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut a = rsp;
        while a < rsp + 32768 && out.len() < 8 {
            let Some(w) = mem.u64(a) else { break };
            a += 8;
            if !self.in_exec(w) {
                continue;
            }
            let m = match self.lookup(w) {
                Some(m) => m,
                None => continue,
            };
            if is_runtime(&m.path) {
                continue;
            }
            if after_call(mem, w) {
                out.push(w);
            }
        }
        out
    }
}

fn after_call(mem: &mut Mem, ra: u64) -> bool {
    let b = |mem: &mut Mem, d: u64| mem.byte(ra.wrapping_sub(d));
    if b(mem, 5) == Some(0xe8) {
        return true;
    }
    for d in [2u64, 3, 6, 7] {
        if b(mem, d) == Some(0xff) {
            if let Some(m) = b(mem, d - 1) {
                if m & 0x38 == 0x10 {
                    return true;
                }
            }
        }
    }
    false
}
