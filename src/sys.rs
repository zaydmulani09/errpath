use libc::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Read,
    Write,
    Open,
    Close,
    Sync,
    Mem,
    Rename,
    Unlink,
    Mkdir,
    Truncate,
    Link,
    Stat,
    Dir,
    Fd,
    Connect,
    Send,
    Recv,
    Spawn,
    Exec,
    Poll,
    Perm,
    Copy,
    Chdir,
    Access,
}

pub struct FamilyInfo {
    pub family: Family,
    pub name: &'static str,
    pub syscalls: &'static [(i64, &'static str)],
    pub errnos: &'static [i32],
}

pub const FAMILIES: &[FamilyInfo] = &[
    FamilyInfo {
        family: Family::Read,
        name: "read",
        syscalls: &[
            (SYS_read, "read"),
            (SYS_pread64, "pread64"),
            (SYS_readv, "readv"),
            (SYS_preadv, "preadv"),
            (SYS_preadv2, "preadv2"),
        ],
        errnos: &[EIO, EINTR],
    },
    FamilyInfo {
        family: Family::Write,
        name: "write",
        syscalls: &[
            (SYS_write, "write"),
            (SYS_pwrite64, "pwrite64"),
            (SYS_writev, "writev"),
            (SYS_pwritev, "pwritev"),
            (SYS_pwritev2, "pwritev2"),
        ],
        errnos: &[ENOSPC, EIO],
    },
    FamilyInfo {
        family: Family::Open,
        name: "open",
        syscalls: &[
            (SYS_open, "open"),
            (SYS_openat, "openat"),
            (SYS_openat2, "openat2"),
            (SYS_creat, "creat"),
        ],
        errnos: &[EACCES, EMFILE, ENOENT],
    },
    FamilyInfo {
        family: Family::Close,
        name: "close",
        syscalls: &[(SYS_close, "close")],
        errnos: &[EIO],
    },
    FamilyInfo {
        family: Family::Sync,
        name: "sync",
        syscalls: &[
            (SYS_fsync, "fsync"),
            (SYS_fdatasync, "fdatasync"),
            (SYS_msync, "msync"),
            (SYS_sync_file_range, "sync_file_range"),
        ],
        errnos: &[EIO],
    },
    FamilyInfo {
        family: Family::Mem,
        name: "mem",
        syscalls: &[(SYS_mmap, "mmap"), (SYS_brk, "brk"), (SYS_mremap, "mremap")],
        errnos: &[ENOMEM],
    },
    FamilyInfo {
        family: Family::Rename,
        name: "rename",
        syscalls: &[
            (SYS_rename, "rename"),
            (SYS_renameat, "renameat"),
            (SYS_renameat2, "renameat2"),
        ],
        errnos: &[EXDEV, ENOSPC],
    },
    FamilyInfo {
        family: Family::Unlink,
        name: "unlink",
        syscalls: &[
            (SYS_unlink, "unlink"),
            (SYS_unlinkat, "unlinkat"),
            (SYS_rmdir, "rmdir"),
        ],
        errnos: &[EACCES],
    },
    FamilyInfo {
        family: Family::Mkdir,
        name: "mkdir",
        syscalls: &[(SYS_mkdir, "mkdir"), (SYS_mkdirat, "mkdirat")],
        errnos: &[ENOSPC, EACCES],
    },
    FamilyInfo {
        family: Family::Truncate,
        name: "truncate",
        syscalls: &[
            (SYS_truncate, "truncate"),
            (SYS_ftruncate, "ftruncate"),
            (SYS_fallocate, "fallocate"),
        ],
        errnos: &[EIO],
    },
    FamilyInfo {
        family: Family::Link,
        name: "link",
        syscalls: &[
            (SYS_link, "link"),
            (SYS_linkat, "linkat"),
            (SYS_symlink, "symlink"),
            (SYS_symlinkat, "symlinkat"),
        ],
        errnos: &[ENOSPC],
    },
    FamilyInfo {
        family: Family::Stat,
        name: "stat",
        syscalls: &[
            (SYS_stat, "stat"),
            (SYS_lstat, "lstat"),
            (SYS_fstat, "fstat"),
            (SYS_newfstatat, "newfstatat"),
            (SYS_statx, "statx"),
        ],
        errnos: &[EIO],
    },
    FamilyInfo {
        family: Family::Dir,
        name: "dir",
        syscalls: &[(SYS_getdents64, "getdents64"), (SYS_getdents, "getdents")],
        errnos: &[EIO],
    },
    FamilyInfo {
        family: Family::Fd,
        name: "fd",
        syscalls: &[
            (SYS_dup, "dup"),
            (SYS_pipe, "pipe"),
            (SYS_pipe2, "pipe2"),
            (SYS_socket, "socket"),
            (SYS_socketpair, "socketpair"),
            (SYS_accept, "accept"),
            (SYS_accept4, "accept4"),
            (SYS_eventfd2, "eventfd2"),
            (SYS_epoll_create1, "epoll_create1"),
            (SYS_memfd_create, "memfd_create"),
            (SYS_inotify_init1, "inotify_init1"),
            (SYS_timerfd_create, "timerfd_create"),
        ],
        errnos: &[EMFILE],
    },
    FamilyInfo {
        family: Family::Connect,
        name: "connect",
        syscalls: &[(SYS_connect, "connect")],
        errnos: &[ECONNREFUSED],
    },
    FamilyInfo {
        family: Family::Send,
        name: "send",
        syscalls: &[
            (SYS_sendto, "sendto"),
            (SYS_sendmsg, "sendmsg"),
            (SYS_sendmmsg, "sendmmsg"),
        ],
        errnos: &[ECONNRESET],
    },
    FamilyInfo {
        family: Family::Recv,
        name: "recv",
        syscalls: &[
            (SYS_recvfrom, "recvfrom"),
            (SYS_recvmsg, "recvmsg"),
            (SYS_recvmmsg, "recvmmsg"),
        ],
        errnos: &[ECONNRESET],
    },
    FamilyInfo {
        family: Family::Spawn,
        name: "spawn",
        syscalls: &[
            (SYS_fork, "fork"),
            (SYS_vfork, "vfork"),
            (SYS_clone, "clone"),
            (SYS_clone3, "clone3"),
        ],
        errnos: &[EAGAIN],
    },
    FamilyInfo {
        family: Family::Exec,
        name: "exec",
        syscalls: &[(SYS_execve, "execve"), (SYS_execveat, "execveat")],
        errnos: &[ENOENT, EACCES],
    },
    FamilyInfo {
        family: Family::Poll,
        name: "poll",
        syscalls: &[
            (SYS_nanosleep, "nanosleep"),
            (SYS_clock_nanosleep, "clock_nanosleep"),
            (SYS_poll, "poll"),
            (SYS_ppoll, "ppoll"),
            (SYS_select, "select"),
            (SYS_pselect6, "pselect6"),
            (SYS_epoll_wait, "epoll_wait"),
            (SYS_epoll_pwait, "epoll_pwait"),
            (SYS_epoll_pwait2, "epoll_pwait2"),
            (SYS_wait4, "wait4"),
        ],
        errnos: &[EINTR],
    },
    FamilyInfo {
        family: Family::Perm,
        name: "perm",
        syscalls: &[
            (SYS_chmod, "chmod"),
            (SYS_fchmod, "fchmod"),
            (SYS_fchmodat, "fchmodat"),
            (SYS_chown, "chown"),
            (SYS_fchown, "fchown"),
            (SYS_lchown, "lchown"),
            (SYS_fchownat, "fchownat"),
            (SYS_utimensat, "utimensat"),
            (SYS_utime, "utime"),
            (SYS_utimes, "utimes"),
            (SYS_futimesat, "futimesat"),
        ],
        errnos: &[EPERM],
    },
    FamilyInfo {
        family: Family::Copy,
        name: "copy",
        syscalls: &[
            (SYS_copy_file_range, "copy_file_range"),
            (SYS_sendfile, "sendfile"),
            (SYS_splice, "splice"),
        ],
        errnos: &[EIO],
    },
    FamilyInfo {
        family: Family::Chdir,
        name: "chdir",
        syscalls: &[(SYS_chdir, "chdir"), (SYS_fchdir, "fchdir")],
        errnos: &[EACCES],
    },
    FamilyInfo {
        family: Family::Access,
        name: "access",
        syscalls: &[
            (SYS_access, "access"),
            (SYS_faccessat, "faccessat"),
            (SYS_faccessat2, "faccessat2"),
        ],
        errnos: &[EACCES],
    },
];

pub fn info(f: Family) -> &'static FamilyInfo {
    FAMILIES.iter().find(|i| i.family == f).unwrap()
}

pub fn family_of(nr: i64) -> Option<Family> {
    FAMILIES
        .iter()
        .find(|i| i.syscalls.iter().any(|s| s.0 == nr))
        .map(|i| i.family)
}

pub fn syscall_name(nr: i64) -> String {
    for i in FAMILIES {
        for s in i.syscalls {
            if s.0 == nr {
                return s.1.to_string();
            }
        }
    }
    format!("syscall_{}", nr)
}

pub fn syscall_by_name(name: &str) -> Option<i64> {
    FAMILIES
        .iter()
        .flat_map(|i| i.syscalls.iter())
        .find(|s| s.1 == name)
        .map(|s| s.0)
}

pub fn family_by_name(name: &str) -> Option<Family> {
    FAMILIES.iter().find(|i| i.name == name).map(|i| i.family)
}

const ERRNOS: &[(i32, &str)] = &[
    (EPERM, "EPERM"),
    (ENOENT, "ENOENT"),
    (EINTR, "EINTR"),
    (EIO, "EIO"),
    (EAGAIN, "EAGAIN"),
    (ENOMEM, "ENOMEM"),
    (EACCES, "EACCES"),
    (EXDEV, "EXDEV"),
    (EMFILE, "EMFILE"),
    (ENOSPC, "ENOSPC"),
    (EPIPE, "EPIPE"),
    (ECONNREFUSED, "ECONNREFUSED"),
    (ECONNRESET, "ECONNRESET"),
    (EDQUOT, "EDQUOT"),
    (EROFS, "EROFS"),
    (EBADF, "EBADF"),
    (EINVAL, "EINVAL"),
    (ENFILE, "ENFILE"),
    (EFBIG, "EFBIG"),
    (ETIMEDOUT, "ETIMEDOUT"),
];

pub fn errno_name(e: i32) -> String {
    ERRNOS
        .iter()
        .find(|x| x.0 == e)
        .map(|x| x.1.to_string())
        .unwrap_or_else(|| format!("errno{}", e))
}

pub fn errno_by_name(n: &str) -> Option<i32> {
    ERRNOS
        .iter()
        .find(|x| x.1.eq_ignore_ascii_case(n))
        .map(|x| x.0)
}

pub fn transient(e: i32) -> bool {
    e == EINTR || e == EAGAIN
}

pub fn signal_name(s: i32) -> String {
    let n = match s {
        SIGSEGV => "SIGSEGV",
        SIGABRT => "SIGABRT",
        SIGBUS => "SIGBUS",
        SIGFPE => "SIGFPE",
        SIGILL => "SIGILL",
        SIGKILL => "SIGKILL",
        SIGTERM => "SIGTERM",
        SIGPIPE => "SIGPIPE",
        SIGTRAP => "SIGTRAP",
        SIGSYS => "SIGSYS",
        SIGXFSZ => "SIGXFSZ",
        SIGINT => "SIGINT",
        SIGHUP => "SIGHUP",
        SIGUSR1 => "SIGUSR1",
        SIGUSR2 => "SIGUSR2",
        SIGALRM => "SIGALRM",
        _ => return format!("signal {}", s),
    };
    n.to_string()
}

pub fn crash_signal(s: i32) -> bool {
    matches!(
        s,
        SIGSEGV | SIGABRT | SIGBUS | SIGFPE | SIGILL | SIGTRAP | SIGSYS
    )
}

#[allow(non_upper_case_globals)]
pub fn fd_arg(nr: i64) -> bool {
    if nr == SYS_msync {
        return false;
    }
    matches!(
        family_of(nr),
        Some(
            Family::Read
                | Family::Write
                | Family::Close
                | Family::Sync
                | Family::Dir
                | Family::Copy
        )
    ) || matches!(
        nr,
        SYS_fstat | SYS_ftruncate | SYS_fallocate | SYS_fchmod | SYS_fchown | SYS_fchdir
    )
}

#[allow(non_upper_case_globals)]
pub fn path_arg(nr: i64) -> Option<usize> {
    match nr {
        SYS_open | SYS_creat | SYS_stat | SYS_lstat | SYS_unlink | SYS_rmdir | SYS_mkdir
        | SYS_rename | SYS_access | SYS_chdir | SYS_truncate | SYS_link | SYS_symlink
        | SYS_chmod | SYS_chown | SYS_lchown | SYS_execve | SYS_utime | SYS_utimes => Some(0),
        SYS_openat | SYS_openat2 | SYS_newfstatat | SYS_statx | SYS_unlinkat | SYS_mkdirat
        | SYS_renameat | SYS_renameat2 | SYS_faccessat | SYS_faccessat2 | SYS_fchmodat
        | SYS_fchownat | SYS_utimensat | SYS_linkat | SYS_execveat | SYS_futimesat => Some(1),
        SYS_symlinkat => Some(0),
        _ => None,
    }
}
