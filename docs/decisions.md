# Decisions

This document tries to capture major decisions about the project that would otherwise become tacit knowledge

## When to add decisions

New decision be added to documentation whenever concrete decisions are made about product architecture and direction that affect how developers structure and evaluate potential solutions.
Avoid adding decisions for trivial decisions, style choices, or subjects that do not impact architecture decisions.
Avoid adding decisions for high-level concept or nebulous ideals.

## Decisions

### Use Rust for server-side code and tools
All server-side code and tools will be written in Rust, organized as a Cargo workspace.
This covers services, background jobs, APIs, external integrations, and command-line or operational tooling.
Client-side code running in a browser is out of scope.
Build, CI, and deploy scripts are also out of scope.

### Manage crate versions in workspace
All crate versions should be managed in the central workspace whenever practical.

### Tokio is the async runtime for all async Rust code

### Use Axum for http routing and request handling for all services

### Use Datastar for reactive web UI
The server renders HTML and pushes updates to the browser over server-sent events (SSE).
Client-side behavior is declared with Datastar `data-*` attributes rather than custom JavaScript.

### Use Maud for server side html rendering
Markup is written with the `html!` macro in Rust functions, and fragments are composed by calling those functions.

### Serve from any url path prefix
Services SHALL work unchanged whether they are served at the root of a domain or under any path prefix, and SHALL NOT assume they run at the root.
- Every URL a service sends to the browser (links, form and Datastar action URLs, asset and stream URLs, redirects) is relative to the current page, never root-absolute and never an absolute URL naming a host.
- Cookies are scoped without naming a root path, so they cover the prefix the service is served under.
- Routes are still defined at the root on the server; a proxy serving a prefix strips it before forwarding.
- No configuration names the prefix.

### Use SQLite through sqlx for persistent data
Persistent data, such as students, progress, statistics, and practice sessions, is stored in a SQLite database accessed with the `sqlx` crate.
- The database is a single local file opened by the server; no separate database service is run.
- The database runs in WAL mode so reads are not blocked by writes.
- Schema changes are made with `sqlx` migrations that run when the server starts.
- Backups use the SQLite backup API, `VACUUM INTO`, or a streaming tool such as Litestream, never a plain copy of the database file while the server is running.
- Revisit this decision, most likely in favor of PostgreSQL, if the service must run as more than one instance or across more than one host.

### Measure progress per fact against a fixed accuracy goal
A student's progress in an exercise is worked out from their recent answers to each of its facts, not stored and not tracked per exercise.
- Facts are tracked for each student whichever exercise or test asks them, so every answer that tests a fact counts toward each exercise that asks it; each answer records the facts it tested, with a mistake against each fact whose digits had a wrong key.
- Accuracy is worked out from however many recent answers there are, with one more counted as a mistake while there are too few, rather than waiting for a minimum number of answers.
- The goal is a fixed accuracy on every fact an exercise covers, rather than the student's own average, so an exercise can be achieved; progress sums each fact's accuracy up to the goal, so a strong fact never makes up for a weak one.
- Exercises have no levels and no speed goals; speed is still used to pick a student's weakest facts.
- Exercises are recommended, never locked.
- The coach clears progress by recording when it cleared each fact, for the exercises that are not random, and each random exercise, rather than by deleting answers, so statistics keep every answer; answers before a clear count toward neither progress nor question choice in the exercises it covers.
- An exercise at its goal can still be practiced, but its answers pay half the gold, judged by its progress as each practice session starts, rather than by whether its goal was ever reached, and held for the whole session so the exercise that reaches the goal is paid in full, so gold leads students to what they have not yet achieved.

### Make questions from the facts they test
Questions are made by choosing the facts they test, then the numbers that ask them, rather than by choosing random numbers, so practice goes to the facts a student most needs.
- Facts are chosen by weight, favoring facts furthest from the accuracy goal, whether never answered, answered only a few times, or recently missed, and facts not answered for days; facts at the goal get no extra weight, so practice goes to what progress still needs.
- A question worked in columns chooses each column's fact from right to left, within the limits its exercise sets, such as how many columns may carry.
- Addition and multiplication facts are stored larger number first, and which way round to ask one is chosen separately.

### Keep exercises, lessons and tests separate
Exercises practice a skill, lessons teach one, and tests measure proficiency, so each is its own kind of activity rather than a variant of another.
- Code, URLs, data and documentation name each by its own term; what practices a skill is an exercise, never a lesson.
- Lessons and tests get their own definitions, pages and records when they are built, rather than reusing those of exercises.

### Value answers by each student's recent pace
Gold is paid so that a student earns a fixed amount per minute of practice before other factors, by valuing each answer from their own recent pace in the exercise, rather than by a formula meant to suit every exercise and student.
- Only a rolling average of each student's practice time an answer in each exercise is stored, with how many answers it averages, up to 10, not the answer times it comes from, and each answer updates it.
- A student without a pace in an exercise is paced by their first answer itself, rather than by a starting value, so the first exercise pays the full rate whatever its first question.
- Store prices are set in gold per minute of practice, which this keeps steady.

### Lead students on with bonuses a coach hands out
Gold is multiplied by bonuses that a coach gives each student once a day on the exercises they most need, rather than by a lasting multiplier for each exercise, so gold leads students where the coach decides.
- The coach runs on a student's first visit of the day rather than as a scheduled job, and bonuses last only that day, to reward daily practice.
- A bonus pays on completing the exercise, from the gold earned in it, rather than on each answer, so leaving an exercise unfinished earns nothing from it.
- Only one bonus is active at a time: completing an exercise uses up the lowest waiting on it.
- Reaching an exercise's accuracy goal awards gold once; the goals reached are stored so that letting an exercise slip back never awards it again.
- Exercises that mix a skill's facts at random are marked as such and award twice the gold for their goal, since it takes the whole skill.
- Having every exercise of a skill at its goal at once completes the skill, which awards gold once; completed skills are stored like goals reached.
