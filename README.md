# errpath

`errpath -- <command args>` runs an unmodified Linux program many times. In each run it makes one system call site fail with a realistic errno, then tells you which failures made the program crash, hang, or exit 0 with missing or wrong output.

![errpath finding silent data loss in a small C program and in sqlite3](docs/demo.gif)

The recording is also in [docs/demo.mp4](docs/demo.mp4).

## Install

x86_64 Linux only. This puts a static binary in the current directory:

```
curl -fsSL https://github.com/zaydmulani09/errpath/releases/latest/download/errpath-x86_64-linux.tar.gz | tar xz errpath
```

Or build it with Rust:

```
cargo install --locked --git https://github.com/zaydmulani09/errpath
```

It needs a kernel with seccomp filters and `PTRACE_O_TRACESECCOMP` (anything from the last ten years; developed on 6.18). The tests also need a C compiler (`cc`).

For function names in stripped distro binaries, install `debuginfod` (Ubuntu: `apt install debuginfod`), set `DEBUGINFOD_URLS` and pass `--debuginfod`. Without it errpath still prints `module+offset`, which you can feed to `addr2line` later. Debug files under `/usr/lib/debug/.build-id` are used automatically.

## What it does

Most programs are only ever run on machines where `write` succeeds, `malloc` returns memory and `close` is a formality. The code that handles the other cases is rarely executed and often wrong. errpath executes it on purpose:

1. It runs your command once under ptrace and records every call site of every fallible system call (`write`, `openat`, `fsync`, `mmap`, `rename`, `getdents64` and others, 92 syscalls in 24 families). A call site is the syscall family plus the chain of return addresses in your program, so `fwrite` on line 12 and `fwrite` on line 30 are different sites.
2. For each site it reruns the command in a fresh copy of the working directory and makes that site fail: `write` gets `ENOSPC` or `EIO`, `openat` gets `EACCES`, `EMFILE` or `ENOENT`, `mmap` and `brk` fail the way the kernel fails them when memory runs out, `fsync` and `close` report `EIO`, and so on.
3. It compares each run with a clean run and sorts the result into one of these outcomes:

| outcome | meaning |
|---|---|
| `crash` | killed by SIGSEGV, SIGABRT, SIGBUS or similar (any process in the tree) |
| `hang` | still running after the timeout |
| `silent` | exit 0, but stdout or the files in the working directory differ from the clean run, or `fsync`/`close` failed on a file with unsynced data and nobody noticed |
| `warned` | like `silent`, but something was printed on stderr |
| `lost-input` | nonzero exit, and an input file is gone or shorter with its content nowhere else |
| `error` | nonzero exit, the program noticed (this is the good outcome) |
| `ok` | exit 0 and identical output, the program recovered |

The first five are findings. Each one gets an id, and `errpath replay <id>` reruns exactly that failure so you can look at it, attach a debugger, or check a fix.

## Usage

Run it in the directory your command works in. That directory is copied for every run, so the real one is never touched.

```
$ errpath -- ./notes
   ID  OUTCOME     CALL                   ERRNO   VIA          CALL SITE               WHAT HAPPENED
    1  silent      write(stdout)          EIO     exit         _start+0x25 at exit     exit 0, stdout: truncated 16 -> 0 bytes
    2  silent      write(stdout)          ENOSPC  exit         _start+0x25 at exit     exit 0, stdout: truncated 16 -> 0 bytes
    3  silent      write(notes.txt)       EIO     fprintf      main+0x46 (notes.c:11)  exit 0, notes.txt: shorter and different 12492 -> 126 bytes
    4  silent      write(notes.txt)       ENOSPC  fprintf      main+0x46 (notes.c:11)  exit 0, notes.txt: shorter and different 12492 -> 126 bytes
    5  silent      close(notes.txt)       EIO     fclose       main+0x59 (notes.c:12)  close(notes.txt) returned EIO, program still exited 0
    6  silent      write(notes.txt)       EIO     fclose       main+0x59 (notes.c:12)  exit 0, notes.txt: truncated 12492 -> 12288 bytes
    7  silent      write(notes.txt)       ENOSPC  fclose       main+0x59 (notes.c:12)  exit 0, notes.txt: truncated 12492 -> 12288 bytes

8 call sites, 13 runs: 7 silent, 4 error, 2 ok
report: .errpath/report.md  reproduce one with: errpath replay ID
```

`notes` is [tests/progs/notes.c](tests/progs/notes.c): it checks `fopen` but not `fprintf`, `fclose` or the final `printf`. The `fopen` failures (`EACCES`, `EMFILE`, `ENOENT`) show up as `error` and are hidden unless you pass `--all`.

```
$ errpath replay 6
replay 6: write on notes.txt fails with EIO at main+0x59 (notes.c:12)
  occurrence 1 of 1 and every later one
  command: ./notes

program stdout:
  | saved 300 notes
program stderr: (empty)

exit status: 0
failures injected: 1
outcome: silent  exit 0, notes.txt: truncated 12492 -> 12288 bytes
  notes.txt: truncated 12492 -> 12288 bytes
working copy after the run: /tmp/errpath-replay-6-14604
```

The working copy is kept so you can look at the truncated file. `--rm` deletes it instead.

`.errpath/report.json` has every run with the full symbolized stack, and `.errpath/report.md` is the same for humans:

```
### 6 silent write on notes.txt (EIO), occurrence 1 of 1, persistent

libc.so.6+0x11c484 write+0x14 write.c:26
libc.so.6+0x93745 _IO_file_write+0x35 fileops.c:1183
libc.so.6+0x92341 _IO_do_write+0xb1 fileops.c:428
libc.so.6+0x91810 _IO_file_close_it+0x150 fileops.c:135
libc.so.6+0x85191 fclose+0x111 iofclose.c:53
notes+0x1222 main+0x59 notes.c:12
libc.so.6+0x2a1ca __libc_start_call_main libc_start_call_main.h:58
```

Options:

```
  -C, --workdir DIR   directory copied fresh for every run (default: current directory)
      --stdin FILE    file fed to the program on stdin (default: /dev/null)
  -j, --jobs N        parallel runs (default: number of CPUs)
      --timeout SECS  a run that takes longer is a hang (default: 10x the clean run, at least 2s)
      --nth LIST      which occurrences of each call site to fail, e.g. 1,2,last (default: 1)
      --mode MODE     natural, once, persist or both
      --only LIST     only these syscalls or families, e.g. write,fsync or mem
      --errno LIST    use these errnos for every call site instead of the built-in table
      --depth N       application stack frames that identify a call site (default: 6)
      --include-loader  also fail calls the dynamic loader makes before main
      --check CMD     shell command run in the working copy after a run that exits 0 with
                      different bytes; if its output matches the clean run, the
                      difference is treated as harmless
      --ignore-stdout don't compare stdout with the clean run (for chatty tools)
      --debuginfod    fetch missing debug info with debuginfod-find for symbol names
  -o, --out DIR       where report.json and report.md are written (default: .errpath)
      --all           list every run, not only findings
      --json          print the JSON report on stdout instead of the table
```

Shell commands work too, and every process in the tree is traced. `errpath -- sh -c 'sort -n in.txt | gzip > out.gz'` reports 14 `warned` runs: sort fails and prints a message, gzip compresses whatever arrived, and the pipeline exits 0 because the shell only reports the status of the last command.

`errpath show [--all]` prints the table of the last report again. The exit status is 0 when nothing was found, 1 when there are findings and 2 when errpath itself failed, so it can gate a CI job.

## How it works

**Tracing.** errpath forks, the child calls `PTRACE_TRACEME`, stops, installs a seccomp filter and execs the command. The filter returns `SECCOMP_RET_TRACE` only for the syscalls under test and lets everything else (futex, clock_gettime, getpid, ...) run at full speed. Forks, vforks, threads and execs are followed with `PTRACE_O_TRACEFORK` and friends, so pipelines like `tar czf` (which runs gzip) are covered as one program.

**Call sites.** At each traced syscall errpath reads the registers and unwinds the user stack with the [framehop](https://github.com/mstange/framehop) crate, using the `.eh_frame` CFI that is present even in stripped distro binaries, with a frame pointer fallback. If that yields no frame in the application, it scans the stack for words that point into executable mappings right after a `call` instruction. Every address is turned into `module path + offset` with `/proc/PID/maps` and the ELF program headers, so keys are stable across runs despite ASLR. The key hashes the syscall family with the first 6 frames outside libc, the dynamic loader, libstdc++ and libgcc. That makes `fwrite` at two lines two sites, but keeps `brk` and `mmap` inside one `malloc` call together, which matters below. Sites whose stack is only the dynamic loader (startup before `main`) are skipped unless you pass `--include-loader`.

**Injection.** In an exploration run the filter only traps the family under test. When the target site reaches the chosen occurrence, errpath sets `orig_rax` to -1 so the kernel skips the call and writes `-errno` into `rax`. Three families need more care to stay realistic:

- `brk` is never answered with `-ENOMEM`; the kernel returns the unchanged break. errpath rewrites the argument to 0, lets the call run, and restores `rdi` on the way out (glibc keeps the requested address in that register across the syscall, so leaving it at 0 makes glibc believe the call worked).
- `close` really closes the descriptor and then reports `EIO`, the way NFS does. It is only injected when the file had writes that were not followed by `fsync`, because that is the only case where a real `close` can fail with lost data. `close` on read-only descriptors is not explored at all.
- `EINTR` and `EAGAIN` are injected once, everything else (`ENOSPC`, `EIO`, `ENOMEM`, ...) keeps failing at that call site from that occurrence on, like a full disk or a dead device would. Because `brk` and `mmap` inside one `malloc` share a key, an out of memory condition makes both the heap and the mmap fallback fail, and `malloc` really returns NULL.

`dup2` and `dup3` are not failed: with a valid target descriptor they have no realistic error.

**Oracle.** The command first runs twice cleanly, 1.1 seconds apart. Files and stdout that differ between those two runs are left out of every comparison. Each exploration run gets its own copy of the working directory (mtimes preserved, access times set to a fixed value so tools that store atime are deterministic), its own `TMPDIR`, stdin from a file and stdout and stderr captured to files. After the run errpath snapshots the copy, hashes every file and compares with the clean run. It reports truncation precisely when the new content is a prefix of the old. `lost-input` compares against the directory before the program ran: an input that vanished or shrank and whose content does not exist anywhere in the result tree.

Byte differences are not always harm. `--check 'tar xzf out.tgz -O | md5sum'` runs a command in each changed working copy and treats the run as `ok` if its output matches the clean run.

**Report.** Stacks are symbolized with `.symtab`/`.dynsym` and DWARF through the `addr2line` crate, from the binary, from `/usr/lib/debug/.build-id`, or from `debuginfod-find`. Runs execute in parallel, one tracer thread per run.

## Results on real tools

[bench/real-tools.sh](bench/real-tools.sh) builds small inputs and runs errpath on 17 commands from Ubuntu 24.04 packages (x86_64, 4 cores, kernel 6.18). Default settings: first occurrence of every call site, built-in errno table. The time includes the fixed 1.1 second gap between the two clean runs.

| tool | command | call sites | runs | time | crash | hang | silent | warned | lost-input | error | ok |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| awk (mawk 1.3.4) | `mawk { s += $1 } END { print s > "sum.txt" } nums.txt` | 9 | 14 | 1.2s | 0 | 0 | 0 | 0 | 0 | 12 | 2 |
| bzip2 1.0.8 | `bzip2 -k data.txt` | 24 | 34 | 1.3s | 0 | 0 | 0 | 0 | 0 | 26 | 8 |
| cp (coreutils 9.4) | `cp -r src dst` | 41 | 55 | 1.4s | 0 | 0 | 0 | 0 | 0 | 38 | 17 |
| git 2.43.0 | `git -c gc.auto=0 commit -qam second` | 282 | 391 | 3.2s | 0 | 0 | 2 | 5 | 2 | 145 | 237 |
| gzip 1.12 | `gzip -k data.txt` | 13 | 19 | 1.3s | 0 | 0 | 0 | 0 | 0 | 17 | 2 |
| jq 1.7 | `jq -c '.[] \| select(.score > 3) \| {id, name}' in.json` | 15 | 19 | 1.2s | 5 | 0 | 0 | 0 | 0 | 7 | 7 |
| GNU patch 2.7.6 | `patch -p0 -i fix.patch` (with `--ignore-stdout`) | 31 | 48 | 1.3s | 1 | 0 | 0 | 0 | 0 | 25 | 22 |
| GNU sed 4.9 | `sed -i s/1/one/ conf.txt` | 21 | 31 | 1.3s | 0 | 0 | 0 | 0 | 0 | 16 | 15 |
| sort (coreutils 9.4) | `sort -n -o out.txt in.txt` | 18 | 25 | 1.3s | 0 | 0 | 0 | 0 | 0 | 19 | 6 |
| split (coreutils 9.4) | `split -l 5000 big.txt part_` | 13 | 17 | 1.2s | 0 | 0 | 0 | 0 | 0 | 14 | 3 |
| sqlite3 3.45.1 | `sqlite3 db.sqlite < script.sql` | 65 | 97 | 1.5s | 0 | 0 | 4 | 0 | 0 | 46 | 47 |
| GNU tar 1.35 | `tar czf out.tgz proj` (with `--check`) | 70 | 89 | 1.7s | 0 | 0 | 0 | 0 | 0 | 51 | 38 |
| GNU tar 1.35 | `tar xf arch.tar` | 40 | 60 | 1.3s | 0 | 0 | 0 | 0 | 0 | 27 | 33 |
| UnZip 6.00 | `unzip arch.zip` | 35 | 54 | 1.4s | 0 | 0 | 9 | 0 | 0 | 29 | 16 |
| UnZip 6.00 | `unzip -p arch.zip docs/a.txt` | 17 | 29 | 1.3s | 0 | 0 | 4 | 0 | 0 | 17 | 8 |
| xz 5.4.5 | `xz -k data.txt` | 19 | 24 | 1.3s | 0 | 0 | 0 | 0 | 0 | 18 | 6 |
| Zip 3.0 | `zip -r out.zip docs` | 43 | 65 | 1.4s | 0 | 0 | 14 | 0 | 0 | 24 | 27 |

Two full runs of the script gave the same counts. gzip, bzip2, xz, cp, sort, split, sed, mawk and tar handled every injected failure by exiting nonzero with a message or by recovering.

What the findings are, as observed behavior with the versions above. These are results of injected failures, not bug reports, and some of them are reasonable design choices. To look at one yourself, run the script and then `cd /tmp/errpath-real-tools/<tool>/w && errpath replay <id> --report ../report/report.json`.

- **sqlite3, ids 1 and 2.** When writing query results to stdout fails with `ENOSPC` or `EIO`, the shell prints nothing and exits 0. The same happens outside errpath: `sqlite3 shop.db < report.sql > /dev/full; echo $?` prints `0` (shown at the end of the demo). The official 3.55.0 binary does the same, and `sqlite3 shop.db .dump > backup.sql` on a disk that fills up leaves a truncated backup with exit 0. Ids 3 and 4: if reading the SQL script from stdin fails, the shell treats it as end of input, runs nothing and exits 0. (The `EINTR` variant needs a signal handler installed without `SA_RESTART`, which the shell does not normally have, so id 3 is less realistic than id 4.)
- **unzip -p, ids 1 to 4.** Write errors on stdout are ignored: the extracted data is cut off at 43358 or 65536 of 108894 bytes and unzip exits 0. Confirmed without errpath with `unzip -p arch.zip docs/a.txt > /dev/full; echo $?`, which prints `0`. Someone else had already reported this one to Debian, with a patch, in [#1157635](https://bugs.debian.org/cgi-bin/bugreport.cgi?bug=1157635). In plain `unzip arch.zip`, ids 1 to 8 are the same ignored stdout errors, which only lose the progress lines. Id 9: the result of `fclose` on an extracted file is ignored (`extract.c:2122`), so a delayed write error (`EIO` from `close`, as NFS reports it) is not noticed.
- **zip -r, ids 2 to 6.** If the directory cannot be opened or read, zip stores an empty directory entry and exits 0 without a warning. Confirmed without errpath: as a non-root user, `zip -r out.zip docs` with an unreadable `docs` exits 0 and `unzip -l` lists only `docs/`. This was also already reported to Debian, in [#1157634](https://bugs.debian.org/cgi-bin/bugreport.cgi?bug=1157634). Ids 8 and 9: an `EIO` while reading an input file is reported as `zip warning: file size changed while zipping` on stdout, the entry is stored with the wrong content and the exit status is 0. Ids 10, 11, 13 and 14 are ignored stdout write errors. Id 1: an `EIO` from `fstatat` on one input file leaves an archive of 160 bytes instead of 45584, with exit 0. Id 12: the same error on the directory gives a smaller archive and exit 0. Id 7 is the `EINTR` version of ids 8 and 9 (see the note on realism below).
- **patch, id 1.** If the first heap allocation fails, patch prints `out of memory` and then dies with SIGSEGV. Confirmed without errpath: `prlimit --data=150000 patch -p0 -i fix.patch -o out.txt` also prints `out of memory` and segfaults. (The run uses `--ignore-stdout` because patch prints a harmless note on stdout when `faccessat` fails.)
- **jq, ids 1 to 5.** On allocation failure jq prints `jq: error: cannot allocate memory` and calls `abort()`. That is deliberate in jq's allocator wrapper; errpath lists it as a crash because the process dies by SIGABRT.
- **git.** Ids 3 to 7: when unlinking a temporary object or a lock file fails, git warns and exits 0, leaving the file behind. Id 2: the `fclose` result for `.git/COMMIT_EDITMSG` is ignored. Id 1 only happens if `.git/index` disappears between two calls, which is unlikely. Ids 8 and 9 are flagged as `lost-input` because the previous commit message in `.git/COMMIT_EDITMSG` is overwritten before the write fails; that file is scratch space, so nothing of value is lost.
- **tar czf** without `--check` reports 13 `silent` runs: when the user and group lookups (`/etc/passwd`, `/etc/group`, `nsswitch.conf`) fail, tar stores numeric ids instead of names, and when `fstatat` on the archive fails it pads the gzip stream to a full record. The archive contents are intact in every case, which is what the `--check` command verifies.

Overhead: a traced syscall costs about 25 microseconds (stop, register read, unwind, resume). `dd if=in.bin of=out.bin bs=1` with 20000 bytes makes 40010 traced calls and took 1.05 s under errpath against 9 ms natively. Syscalls outside the families under test are not stopped at all. Exploration runs are parallel, and `git commit` with `--nth 1,2,last --mode both` (922 runs) took 5.5 s on 4 cores.

## Limits

- **x86_64 Linux only.** Register layout, syscall numbers and the seccomp architecture check are written for it.
- **ptrace overhead.** See the numbers above. Programs that make millions of file syscalls will be slow to explore, and timing-sensitive programs may behave differently under tracing.
- **Nondeterminism.** Output that differs between two clean runs is excluded from comparison, but output that contains the current time, random names or PIDs can still produce false `silent` results, because each run produces a new value that the two clean runs did not show. Pin what you can (`SOURCE_DATE_EPOCH`, `GIT_AUTHOR_DATE`, fixed seeds) before exploring. Thread scheduling can change how often a site is reached, so later occurrences (`--nth`) may not line up between runs.
- **Stack unwinding accuracy.** Unwinding uses `.eh_frame`. Code without CFI (JIT output, some hand-written assembly, Go's runtime) can give short or wrong stacks, which merges or splits call sites. Keys ignore libc frames, so two different paths inside libc from the same line of your code count as one site.
- **Realism of errors.** The errno comes from a per-syscall table, not from the context. Some injected errors cannot happen in practice at that point, for example `EINTR` on a regular file or in a process without signal handlers, or `ENOENT` on a file the program just created. The report shows the errno and the target file so you can judge. `--errno` and `--only` narrow the table.
- **What the oracle sees.** Only stdout and the working directory copy are compared. Writes to absolute paths, your home directory or the network are not isolated: they really happen, once per run. `TMPDIR` is redirected per run.
- **Programs that cannot be traced.** Setuid programs, and programs that use ptrace themselves (debuggers, strace) do not work under errpath. If errpath is not root it sets `no_new_privs` before installing the filter.
- **Coverage.** One input, first occurrence of each site by default. A failure on a path that the input never reaches is never tried.

## Comparison with existing tools

- **strace `-e inject`** fails a syscall by number and occurrence count (`-e inject=write:error=ENOSPC:when=3`). It is one manual rule per run and does not know about call sites or judge the outcome. errpath uses the same kernel mechanism but enumerates sites, runs them all and classifies what happened.
- **libfiu** (`fiu-run`, `fiu-ctrl`) wraps libc functions with `LD_PRELOAD` and fails them when you enable a failure point. You choose the points by hand, and calls that bypass the wrapped libc functions (static binaries, raw syscalls, some library internals) are not covered.
- **faultkit** is a library you call from your own code to make operations fail, so it needs changes to the program under test.
- **LFI** (library-level fault injection, Marinescu and Candea) generates interception stubs for library functions from their observed error behavior and runs fault scenarios you write. It works at the library call level rather than the syscall level and does not explore every call site automatically.
- **FIFUZZ** (Jiang et al., USENIX Security 2020) does context-sensitive fault injection on error sites, driven by fuzzing. It needs the program's source and compile-time instrumentation.

errpath works on unmodified binaries, picks the sites itself from a recorded run, identifies them by call stack so results are attached to lines of code, and decides from exit status, signals, timeouts and file contents whether the failure was handled.

## Tests

`cargo test` compiles the C programs in [tests/progs](tests/progs) and checks that errpath finds exactly the expected classes:

| program | bug | expected findings |
|---|---|---|
| `trunc_write.c` | ignores the result of `write` | `silent` (file truncated to 0 bytes, exit 0) |
| `ignore_fsync.c` | ignores the result of `fsync` | `silent` (fsync EIO, exit 0) |
| `malloc_null.c` | uses the result of `malloc` without a NULL check | `crash` (SIGSEGV in memset) |
| `retry_hang.c` | retries `read` on every error, meant for EINTR | `hang` (persistent EIO) |
| `move_first.c` | deletes its input before writing the output | `lost-input` |
| `correct.c` | checks everything, retries only EINTR | none |
| `notes.c` | stdio without checks on `fprintf`/`fclose` | `silent` |

A replay test checks that `errpath replay` reproduces the truncated file. CI runs the same on `ubuntu-latest` ([.github/workflows/ci.yml](.github/workflows/ci.yml)).

## License

MIT, see [LICENSE](LICENSE).
