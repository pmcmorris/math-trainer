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
for student in "patrick Patrick" "erin Erin" "orion Orion" "loxley Loxley"; do
    # Word splitting gives the id and name as separate arguments.
    # shellcheck disable=SC2086
    ./target/debug/math-trainer add-student $student
done
