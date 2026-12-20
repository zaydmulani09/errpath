use crate::unwind::{base_name, is_runtime, Frame};
use object::{Object, ObjectSymbol};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FrameView {
    pub module: String,
    pub offset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SiteView {
    pub call_site: String,
    pub via: String,
    pub frames: Vec<FrameView>,
}

struct ModSyms {
    syms: Vec<(u64, u64, String)>,
    dwarf: Option<addr2line::Loader>,
}

pub struct Symbolizer {
    mods: HashMap<String, Option<ModSyms>>,
    debuginfod: bool,
}

fn build_id_debug(file: &object::File) -> Option<PathBuf> {
    let id = file.build_id().ok()??;
    if id.len() < 2 {
        return None;
    }
    let hex: String = id.iter().map(|b| format!("{:02x}", b)).collect();
    let p = PathBuf::from(format!(
        "/usr/lib/debug/.build-id/{}/{}.debug",
        &hex[..2],
        &hex[2..]
    ));
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

fn build_id_hex(file: &object::File) -> Option<String> {
    let id = file.build_id().ok()??;
    Some(id.iter().map(|b| format!("{:02x}", b)).collect())
}

fn debuginfod_fetch(hex: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("debuginfod-find")
        .arg("debuginfo")
        .arg(hex)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim().to_string());
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

fn has_dwarf(file: &object::File) -> bool {
    use object::ObjectSection;
    file.section_by_name(".debug_info")
        .map(|s| s.size() > 0)
        .unwrap_or(false)
}

impl Symbolizer {
    pub fn new(debuginfod: bool) -> Self {
        Symbolizer {
            mods: HashMap::new(),
            debuginfod,
        }
    }

    fn load(&self, path: &str) -> Option<ModSyms> {
        let data = std::fs::read(path).ok()?;
        let file = object::File::parse(&*data).ok()?;
        let mut syms = Vec::new();
        for s in file.symbols().chain(file.dynamic_symbols()) {
            if s.kind() != object::SymbolKind::Text || s.address() == 0 {
                continue;
            }
            if let Ok(n) = s.name() {
                if !n.is_empty() {
                    syms.push((
                        s.address(),
                        s.size(),
                        addr2line::demangle_auto(n.into(), None).to_string(),
                    ));
                }
            }
        }
        syms.sort_by_key(|s| (s.0, name_rank(&s.2), std::cmp::Reverse(s.1)));
        syms.dedup_by_key(|s| s.0);
        let debug_path: Option<PathBuf> = if has_dwarf(&file) {
            Some(PathBuf::from(path))
        } else if let Some(p) = build_id_debug(&file) {
            Some(p)
        } else if self.debuginfod {
            build_id_hex(&file).and_then(|h| debuginfod_fetch(&h))
        } else {
            None
        };
        let dwarf = debug_path.and_then(|p| addr2line::Loader::new(&p).ok());
        Some(ModSyms { syms, dwarf })
    }

    pub fn resolve(
        &mut self,
        module: &str,
        offset: u64,
        ret: bool,
    ) -> (Option<String>, Option<String>) {
        if !module.starts_with('/') {
            return (None, None);
        }
        if !self.mods.contains_key(module) {
            let m = self.load(module);
            self.mods.insert(module.to_string(), m);
        }
        let Some(m) = self.mods.get(module).and_then(|m| m.as_ref()) else {
            return (None, None);
        };
        let probe = if ret {
            offset.saturating_sub(1)
        } else {
            offset
        };
        let mut func = None;
        let mut loc = None;
        if let Some(d) = &m.dwarf {
            if let Ok(mut frames) = d.find_frames(probe) {
                while let Ok(Some(f)) = frames.next() {
                    if let Some(fun) = &f.function {
                        if let Ok(n) = fun.demangle() {
                            func = Some(n.to_string());
                        }
                    }
                    if let Some(l) = f.location {
                        if let (Some(file), Some(line)) = (l.file, l.line) {
                            let short = Path::new(file)
                                .file_name()
                                .map(|x| x.to_string_lossy().to_string())
                                .unwrap_or_else(|| file.to_string());
                            loc = Some(format!("{}:{}", short, line));
                        }
                    }
                }
            }
        }
        let sym = {
            let i = m.syms.partition_point(|s| s.0 <= probe);
            if i == 0 {
                None
            } else {
                let s = &m.syms[i - 1];
                if probe < s.0 + s.1.max(1) {
                    Some((s.2.clone(), offset - s.0))
                } else {
                    None
                }
            }
        };
        let name = match (func, sym) {
            (_, Some((n, off))) => Some(format!("{}+0x{:x}", n, off)),
            (Some(f), None) => Some(f),
            (None, None) => None,
        };
        (name, loc)
    }

    pub fn view(&mut self, frames: &[Frame], syscall: &str, main_prog: &str) -> SiteView {
        let mut views = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            let (symbol, location) = self.resolve(&f.module, f.offset, i > 0);
            views.push(FrameView {
                module: f.module.clone(),
                offset: format!("0x{:x}", f.offset),
                symbol,
                location,
            });
        }
        let app = frames
            .iter()
            .position(|f| f.module != "?" && !is_runtime(&f.module));
        let call_site = views
            .get(app.unwrap_or(0))
            .map(|v| frame_text(v, main_prog))
            .unwrap_or_else(|| "?".to_string());
        let via = match app {
            Some(i) if i > 0 => views[i - 1]
                .symbol
                .as_deref()
                .map(|s| public_name(s.split('+').next().unwrap_or("")))
                .unwrap_or_else(|| syscall.to_string()),
            _ => syscall.to_string(),
        };
        let call_site = if via == "exit" {
            format!("{} at exit", call_site)
        } else {
            call_site
        };
        SiteView {
            call_site,
            via,
            frames: views,
        }
    }
}

pub fn frame_text(v: &FrameView, main_prog: &str) -> String {
    let base = match &v.symbol {
        Some(s) if v.module == main_prog => s.clone(),
        Some(s) => format!("{}!{}", base_name(&v.module), s),
        None => format!("{}+{}", base_name(&v.module), v.offset),
    };
    match &v.location {
        Some(l) => format!("{} ({})", base, l),
        None => base,
    }
}

fn name_rank(n: &str) -> usize {
    n.chars().take_while(|c| *c == '_').count()
}

pub fn public_name(n: &str) -> String {
    if n.starts_with("__libc_start") {
        return "exit".to_string();
    }
    let mut t = n;
    loop {
        let before = t;
        t = t.trim_start_matches('_');
        for p in ["GI_", "IO_new_", "IO_", "libc_"] {
            if let Some(x) = t.strip_prefix(p) {
                t = x;
            }
        }
        if let Some(x) = t.strip_suffix("_chk") {
            t = x;
        }
        if t == before {
            break;
        }
    }
    t.to_string()
}

#[cfg(test)]
mod tests {
    use super::public_name;

    #[test]
    fn cleans_libc_internal_names() {
        assert_eq!(
            public_name("__GI___utimensat64_helper"),
            "utimensat64_helper"
        );
        assert_eq!(public_name("__fprintf_chk"), "fprintf");
        assert_eq!(public_name("_IO_new_fclose"), "fclose");
        assert_eq!(public_name("__libc_start_call_main"), "exit");
        assert_eq!(public_name("write"), "write");
    }
}
