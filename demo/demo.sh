#!/bin/sh
REPO=$(cd "$(dirname "$0")/.." && pwd)
DEMO=${DEMO_DIR:-/tmp/errpath-demo}
rm -rf "$DEMO"
mkdir -p "$DEMO/notes" "$DEMO/shop"
cc -O1 -g -o "$DEMO/notes/notes" "$REPO/tests/progs/notes.c"
cp "$REPO/tests/progs/notes.c" "$DEMO/notes/"
printf "create table orders(id, total);\ninsert into orders select value, value * 3 from generate_series(1, 500);\nselect count(*), sum(total) from orders;\n" > "$DEMO/shop/report.sql"
export PATH="$REPO/target/release:$PATH"
PS="\033[1;32m$\033[0m "

type_cmd() {
    printf "$PS"
    text="$1"
    i=1
    n=${#text}
    while [ $i -le $n ]; do
        printf '%s' "$(printf '%s' "$text" | cut -c$i)"
        sleep 0.025
        i=$((i + 1))
    done
    printf '\n'
    sleep 0.3
    sh -c "$1"
    sleep 1.6
}

clear
cd "$DEMO/notes"
type_cmd "sed -n '5,13p' notes.c"
type_cmd "errpath -- ./notes"
sleep 2.5
clear
type_cmd "errpath replay 6"
sleep 2
clear
cd "$DEMO/shop"
type_cmd "errpath --stdin report.sql -- sqlite3 shop.db"
sleep 1
type_cmd "sqlite3 shop.db < report.sql > /dev/full; echo \"exit status \$?\""
sleep 3
