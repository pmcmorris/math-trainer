#!/usr/bin/env bash
# Deletes the local development database in the data folder and creates a fresh one
# holding the test students. Run it with the server stopped: a running server keeps
# using the deleted database.
set -euo pipefail

cd "$(dirname "$0")/.."

if pgrep -x math-trainer > /dev/null; then
    echo "math-trainer is running; stop the server before resetting its database." >&2
    exit 1
fi

rm -f data/math-trainer.db data/math-trainer.db-shm data/math-trainer.db-wal

cargo build --quiet --bin math-trainer
# Each student's id, name and birth month, which sets the speed goal they start with.
for student in "patrick Patrick 2016-03" "erin Erin 2018-09" "orion Orion 2020-01" "loxley Loxley 2014-05"; do
    read -r id name born <<< "$student"
    ./target/debug/math-trainer add-student "$id" "$name" --born "$born"
done
