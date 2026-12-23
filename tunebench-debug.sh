#!/bin/sh
# Uruchamia TuneBench pod debuggerem; po wysypie slad trafia do crash.log.
dir=$(dirname "$(readlink -f "$0")")
exec gdb -batch -ex "set debuginfod enabled off" -ex "set pagination off" \
    -ex run -ex "thread apply all bt" \
    --args "$dir/app/target/release/tunebench" "$@" > "$dir/crash.log" 2>&1
