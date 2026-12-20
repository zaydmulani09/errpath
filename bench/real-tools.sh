#!/bin/sh
set -u
ERRPATH=${ERRPATH:-$(cd "$(dirname "$0")/.." && pwd)/target/release/errpath}
ROOT=${1:-/tmp/errpath-real-tools}
rm -rf "$ROOT"
mkdir -p "$ROOT"
cd "$ROOT" || exit 2
export HOME="$ROOT/home" GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_DATE=2026-01-02T00:00:00Z GIT_COMMITTER_DATE=2026-01-02T00:00:00Z
mkdir -p home

setup() {
    mkdir -p "$ROOT/$1/w"
    cd "$ROOT/$1/w" || exit 2
}

run() {
    name=$1
    shift
    cd "$ROOT/$name/w" || exit 2
    start=$(date +%s.%N)
    "$ERRPATH" -q -o "$ROOT/$name/report" ${DEBUGINFOD_URLS:+--debuginfod} "$@" > "$ROOT/$name/table.txt" 2>&1
    end=$(date +%s.%N)
    echo "$start $end" > "$ROOT/$name/time"
}

setup gzip && seq 1 20000 > data.txt
setup bzip2 && seq 1 20000 > data.txt
setup xz && seq 1 20000 > data.txt
setup zip && mkdir docs && seq 1 20000 > docs/a.txt && seq 1 100 > docs/b.txt
setup unzip && mkdir -p /tmp/errpath-zip-src/docs && seq 1 20000 > /tmp/errpath-zip-src/docs/a.txt \
    && (cd /tmp/errpath-zip-src && /usr/bin/zip -qr "$ROOT/unzip/w/arch.zip" docs) && rm -rf /tmp/errpath-zip-src
setup unzip-pipe && cp "$ROOT/unzip/w/arch.zip" .
setup tar-create && mkdir -p proj/src && seq 1 20000 > proj/src/a.txt && seq 1 300 > proj/b.txt
setup tar-extract && mkdir -p p/src && seq 1 20000 > p/src/a.txt && /usr/bin/tar cf arch.tar p && rm -rf p
setup sort && seq 1 50000 | /usr/bin/shuf --random-source=/dev/zero > in.txt
setup cp && mkdir -p src/sub && seq 1 30000 > src/a.txt && seq 1 500 > src/sub/b.txt
setup sed && seq 1 5000 > conf.txt
setup split && seq 1 20000 > big.txt
setup awk && seq 1 5000 > nums.txt
setup jq && python3 -c 'import json; print(json.dumps([{"id": i, "name": "user%d" % i, "score": i % 7} for i in range(300)]))' > in.json
setup sqlite3 && printf 'create table t(a, b);\ninsert into t select value, value * 2 from generate_series(1, 2000);\nselect count(*), sum(b) from t;\n' > script.sql
setup patch && seq 1 200 > file.txt && seq 1 200 | sed 's/^50$/fifty/' > new.txt \
    && diff -u file.txt new.txt | sed 's/new.txt/file.txt/' > fix.patch; rm -f new.txt
setup git && /usr/bin/git init -q repo && cd repo && /usr/bin/git config user.name t && /usr/bin/git config user.email t@example.com \
    && seq 1 100 > a.txt && /usr/bin/git add a.txt && /usr/bin/git commit -qm init && seq 1 200 > a.txt

run gzip -- /usr/bin/gzip -k data.txt
run bzip2 -- /usr/bin/bzip2 -k data.txt
run xz -- /usr/bin/xz -k data.txt
run zip -- /usr/bin/zip -r out.zip docs
run unzip -- /usr/bin/unzip arch.zip
run unzip-pipe -- /usr/bin/unzip -p arch.zip docs/a.txt
run tar-create --check 'tar xzf out.tgz -O | md5sum' -- /usr/bin/tar czf out.tgz proj
run tar-extract -- /usr/bin/tar xf arch.tar
run sort -- /usr/bin/sort -n -o out.txt in.txt
run cp -- /usr/bin/cp -r src dst
run sed -- /usr/bin/sed -i s/1/one/ conf.txt
run split -- /usr/bin/split -l 5000 big.txt part_
run awk -- /usr/bin/mawk '{ s += $1 } END { print s > "sum.txt" }' nums.txt
run jq -- /usr/bin/jq -c '.[] | select(.score > 3) | {id, name}' in.json
run sqlite3 --stdin script.sql -- /usr/bin/sqlite3 db.sqlite
run patch --ignore-stdout -- /usr/bin/patch -p0 -i fix.patch
run git -C repo -- /usr/bin/git -c gc.auto=0 commit -qam second

python3 - "$ROOT" <<'PY'
import json, os, sys
root = sys.argv[1]
order = ["crash", "hang", "silent", "warned", "lost-input", "error", "ok", "not-reached"]
print("| tool | command | call sites | runs | time | crash | hang | silent | warned | lost-input | error | ok |")
print("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
for name in sorted(os.listdir(root)):
    rp = os.path.join(root, name, "report", "report.json")
    if not os.path.exists(rp):
        continue
    r = json.load(open(rp))
    a, b = open(os.path.join(root, name, "time")).read().split()
    c = r["counts"]
    cmd = " ".join(r["command"]).replace("/usr/bin/", "").replace("|", "\\|")
    cells = [str(c.get(k, 0)) for k in ["crash", "hang", "silent", "warned", "lost-input", "error", "ok"]]
    print("| %s | `%s` | %d | %d | %.1fs | %s |" % (name, cmd, r["baseline"]["sites"], len(r["runs"]), float(b) - float(a), " | ".join(cells)))
PY
