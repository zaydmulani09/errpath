use crate::tracer::fnv;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    File,
    Dir,
    Link(String),
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub size: u64,
    pub hash: u64,
}

pub type Tree = BTreeMap<String, Entry>;

pub fn copy_tree(src: &Path, dst: &Path, skip: &[&str]) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    let mut dirs = Vec::new();
    copy_into(src, dst, skip, &mut dirs, true)?;
    for (d, times) in dirs.into_iter().rev() {
        if let Ok(f) = fs::File::open(&d) {
            let _ = f.set_times(times);
        }
    }
    Ok(())
}

fn copy_into(
    src: &Path,
    dst: &Path,
    skip: &[&str],
    dirs: &mut Vec<(std::path::PathBuf, fs::FileTimes)>,
    top: bool,
) -> io::Result<()> {
    let mut names: Vec<_> = fs::read_dir(src)?.filter_map(|e| e.ok()).collect();
    names.sort_by_key(|e| e.file_name());
    for e in names {
        let name = e.file_name();
        if top && skip.iter().any(|s| name == *s) {
            continue;
        }
        let from = e.path();
        let to = dst.join(&name);
        let meta = fs::symlink_metadata(&from)?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            let target = fs::read_link(&from)?;
            std::os::unix::fs::symlink(target, &to)?;
        } else if ft.is_dir() {
            fs::create_dir(&to)?;
            fs::set_permissions(&to, meta.permissions())?;
            copy_into(&from, &to, skip, dirs, false)?;
            dirs.push((to, times_of(&meta)));
        } else if ft.is_file() {
            fs::copy(&from, &to)?;
            if let Ok(f) = fs::File::options().write(true).open(&to) {
                let _ = f.set_times(times_of(&meta));
            }
        }
    }
    Ok(())
}

fn times_of(meta: &fs::Metadata) -> fs::FileTimes {
    let mut t = fs::FileTimes::new();
    if let Ok(m) = meta.modified() {
        t = t.set_modified(m);
    }
    t.set_accessed(std::time::UNIX_EPOCH + std::time::Duration::from_secs(4_070_908_800))
}

pub fn tree_size(root: &Path, skip: &[&str], cap: u64) -> u64 {
    fn walk(p: &Path, skip: &[&str], top: bool, total: &mut u64, cap: u64) {
        let Ok(rd) = fs::read_dir(p) else { return };
        for e in rd.filter_map(|e| e.ok()) {
            if *total > cap {
                return;
            }
            if top && skip.iter().any(|s| e.file_name() == *s) {
                continue;
            }
            let Ok(m) = fs::symlink_metadata(e.path()) else {
                continue;
            };
            if m.is_dir() {
                walk(&e.path(), skip, false, total, cap);
            } else {
                *total += m.len();
            }
        }
    }
    let mut total = 0;
    walk(root, skip, true, &mut total, cap);
    total
}

pub fn hash_file(p: &Path) -> (u64, u64) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut size = 0u64;
    if let Ok(mut f) = fs::File::open(p) {
        let mut buf = vec![0u8; 65536];
        while let Ok(n) = f.read(&mut buf) {
            if n == 0 {
                break;
            }
            size += n as u64;
            h = fnv(h, &buf[..n]);
        }
    }
    (size, h)
}

pub fn snapshot(root: &Path) -> Tree {
    let mut t = Tree::new();
    walk_snap(root, root, &mut t);
    t
}

fn walk_snap(root: &Path, p: &Path, t: &mut Tree) {
    let Ok(rd) = fs::read_dir(p) else { return };
    for e in rd.filter_map(|e| e.ok()) {
        let path = e.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        let Ok(m) = fs::symlink_metadata(&path) else {
            continue;
        };
        let ft = m.file_type();
        if ft.is_symlink() {
            let target = fs::read_link(&path)
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default();
            t.insert(
                rel,
                Entry {
                    kind: Kind::Link(target),
                    size: 0,
                    hash: 0,
                },
            );
        } else if ft.is_dir() {
            t.insert(
                rel,
                Entry {
                    kind: Kind::Dir,
                    size: 0,
                    hash: 0,
                },
            );
            walk_snap(root, &path, t);
        } else if ft.is_file() {
            let (size, hash) = hash_file(&path);
            t.insert(
                rel,
                Entry {
                    kind: Kind::File,
                    size,
                    hash,
                },
            );
        } else {
            t.insert(
                rel,
                Entry {
                    kind: Kind::Other,
                    size: 0,
                    hash: 0,
                },
            );
        }
    }
}

pub fn keep_contents(root: &Path, t: &Tree, limit: u64) -> HashMap<String, Arc<Vec<u8>>> {
    let mut out = HashMap::new();
    let mut total = 0u64;
    for (p, e) in t {
        if e.kind == Kind::File && total + e.size <= limit {
            if let Ok(d) = fs::read(root.join(p)) {
                total += d.len() as u64;
                out.insert(p.clone(), Arc::new(d));
            }
        }
    }
    out
}

pub fn describe_change(
    name: &str,
    old: Option<&[u8]>,
    old_size: u64,
    new: Option<&[u8]>,
    new_size: u64,
) -> String {
    if let (Some(o), Some(n)) = (old, new) {
        if n.len() < o.len() && o.starts_with(n) {
            return format!("{}: truncated {} -> {} bytes", name, o.len(), n.len());
        }
        if n.len() > o.len() && n.starts_with(o) {
            return format!("{}: extra data {} -> {} bytes", name, o.len(), n.len());
        }
    }
    if new_size < old_size {
        format!(
            "{}: shorter and different {} -> {} bytes",
            name, old_size, new_size
        )
    } else {
        format!(
            "{}: content differs ({} -> {} bytes)",
            name, old_size, new_size
        )
    }
}

pub fn diff_trees(
    base: &Tree,
    base_data: &HashMap<String, Arc<Vec<u8>>>,
    other: &Tree,
    other_root: &Path,
    ignore: &HashSet<String>,
) -> Vec<String> {
    let mut out = Vec::new();
    for (p, e) in base {
        if ignore.contains(p) {
            continue;
        }
        match other.get(p) {
            None => {
                if e.kind == Kind::File {
                    out.push(format!("{}: missing (was {} bytes)", p, e.size));
                } else {
                    out.push(format!("{}: missing", p));
                }
            }
            Some(o) if o != e => {
                if e.kind == Kind::File && o.kind == Kind::File {
                    let old = base_data.get(p).map(|d| d.as_slice());
                    let new = if o.size <= 64 << 20 {
                        fs::read(other_root.join(p)).ok()
                    } else {
                        None
                    };
                    out.push(describe_change(p, old, e.size, new.as_deref(), o.size));
                } else {
                    out.push(format!("{}: changed type", p));
                }
            }
            _ => {}
        }
    }
    for (p, o) in other {
        if ignore.contains(p) || base.contains_key(p) {
            continue;
        }
        let parent_new = Path::new(p)
            .parent()
            .map(|x| x.to_string_lossy().to_string())
            .filter(|x| !x.is_empty() && !base.contains_key(x))
            .is_some();
        if parent_new {
            continue;
        }
        match o.kind {
            Kind::File => out.push(format!("{}: unexpected new file ({} bytes)", p, o.size)),
            Kind::Dir => out.push(format!("{}: unexpected new directory", p)),
            _ => out.push(format!("{}: unexpected new entry", p)),
        }
    }
    out
}

pub fn tree_noise(a: &Tree, b: &Tree) -> HashSet<String> {
    let mut out = HashSet::new();
    for (p, e) in a {
        if b.get(p) != Some(e) {
            out.insert(p.clone());
        }
    }
    for p in b.keys() {
        if !a.contains_key(p) {
            out.insert(p.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_truncation_and_growth() {
        assert_eq!(
            describe_change("f", Some(b"hello world"), 11, Some(b"hello"), 5),
            "f: truncated 11 -> 5 bytes"
        );
        assert_eq!(
            describe_change("f", Some(b"ab"), 2, Some(b"abcd"), 4),
            "f: extra data 2 -> 4 bytes"
        );
        assert_eq!(
            describe_change("f", Some(b"abcd"), 4, Some(b"abce"), 4),
            "f: content differs (4 -> 4 bytes)"
        );
    }

    #[test]
    fn copies_and_diffs_trees() {
        let base = std::env::temp_dir().join(format!("errpath-unit-{}", std::process::id()));
        let src = base.join("src");
        fs::create_dir_all(src.join("d")).unwrap();
        fs::write(src.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(src.join("d/b.txt"), "x").unwrap();
        fs::create_dir_all(src.join(".errpath")).unwrap();
        let dst = base.join("dst");
        copy_tree(&src, &dst, &[".errpath"]).unwrap();
        assert!(!dst.join(".errpath").exists());
        let t1 = snapshot(&dst);
        let data = keep_contents(&dst, &t1, 1 << 20);
        fs::write(dst.join("a.txt"), "one\n").unwrap();
        fs::remove_file(dst.join("d/b.txt")).unwrap();
        fs::write(dst.join("new.txt"), "n").unwrap();
        let t2 = snapshot(&dst);
        let d = diff_trees(&t1, &data, &t2, &dst, &HashSet::new());
        assert!(
            d.contains(&"a.txt: truncated 8 -> 4 bytes".to_string()),
            "{:?}",
            d
        );
        assert!(
            d.contains(&"d/b.txt: missing (was 1 bytes)".to_string()),
            "{:?}",
            d
        );
        assert!(
            d.contains(&"new.txt: unexpected new file (1 bytes)".to_string()),
            "{:?}",
            d
        );
        fs::remove_dir_all(&base).unwrap();
    }
}
