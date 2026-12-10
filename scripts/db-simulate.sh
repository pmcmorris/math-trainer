#!/usr/bin/env bash
# Populates the local development database with a month of simulated practice for the
# test student patrick, to try out statistics. Patrick practices on 4 to 6 days of each
# week, 2 to 5 exercises a day, and makes fewer mistakes and answers faster as the month
# goes on. A few facts stay hard for him all month, mostly in the times 7 table, so the
# welcome page has weak facts and exercises to recommend.
#
# Run it on a fresh database, such as right after scripts/db-reset.sh: running it again
# adds another month on top. It is safe to run while the server is running.
set -euo pipefail

cd "$(dirname "$0")/.."

student=patrick
days=30

# How Patrick practices at the start of the month and by its end.
first_mistake_rate=0.30
last_mistake_rate=0.08
first_seconds_per_digit=2.0
last_seconds_per_digit=0.9

# Facts Patrick is slow at, and facts he often gets wrong.
hard_facts=(
    --slow-fact 7x8 --slow-fact 8x9 --slow-fact 63/9
    --missed-fact 6x7 --missed-fact 7x9 --missed-fact 48/6
)

cargo build --quiet --bin math-trainer

# Picks the days to practice, as days ago: 4 to 6 days of each week, and the same share
# of a part week. Listed oldest first.
practice_days=()
for ((week_end = days - 1; week_end >= 0; week_end -= 7)); do
    week_start=$((week_end >= 6 ? week_end - 6 : 0))
    week_days=$((week_end - week_start + 1))
    per_week=$((RANDOM % 3 + 4))
    count=$(((per_week * week_days + 3) / 7))
    practice_days+=($(seq "$week_start" "$week_end" | shuf -n "$count"))
done
mapfile -t practice_days < <(printf '%s\n' "${practice_days[@]}" | sort -rn)

# Prints a value that moves from `first` to `last` as `progress` goes from 0 to 1,
# give or take 10%.
progressing() {
    awk -v first="$1" -v last="$2" -v progress="$3" -v seed="$RANDOM" 'BEGIN {
        srand(seed)
        printf "%.3f", (first + (last - first) * progress) * (0.9 + 0.2 * rand())
    }'
}

for day in "${practice_days[@]}"; do
    progress=$(awk -v day="$day" -v days="$days" 'BEGIN { printf "%.3f", (days - 1 - day) / (days - 1) }')
    mistake_rate=$(progressing "$first_mistake_rate" "$last_mistake_rate" "$progress")
    seconds_per_digit=$(progressing "$first_seconds_per_digit" "$last_seconds_per_digit" "$progress")

    # The day's exercises, one after another, with a short break between them. The last
    # one ends up to 4 hours before this time of day.
    exercises=$((RANDOM % 4 + 2))
    last_minutes_ago=$((RANDOM % 240))
    minutes_between=$((RANDOM % 16 + 10))
    for ((exercise = 1; exercise <= exercises; exercise++)); do
        ./target/debug/math-trainer simulate-exercise "$student" \
            --days-ago "$day" \
            --minutes-ago $((last_minutes_ago + (exercises - exercise) * minutes_between)) \
            --mistake-rate "$mistake_rate" \
            --seconds-per-digit "$seconds_per_digit" \
            "${hard_facts[@]}"
    done
done
