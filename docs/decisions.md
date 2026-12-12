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

### Judge mastery per fact against fixed speed goals
A student's mastery of an exercise is worked out from their recent answers to each of its facts, not stored and not tracked per exercise.
- Facts are tracked for each student whichever exercise or test asks them, so every answer that tests a fact counts toward each exercise that asks it; each answer records the facts it tested, with a mistake against each fact whose digits had a wrong key.
- An exercise whose questions test several facts each, such as column addition, is judged from its own recent answers as a whole, since it asks too many different questions to judge one by one.
- Accuracy is worked out from however many recent answers there are, with one more counted as a mistake while there are too few, rather than waiting for a minimum number of answers.
- Mastery is measured against fixed speeds rather than the student's own average, so an exercise can be achieved; the student's average is still used to pick their weakest facts.
- Each student's speed goal comes from their age and how far they have advanced, so it is worked out rather than set by hand.
- Exercises are recommended, never locked.

### Make questions from the facts they test
Questions are made by choosing the facts they test, then the numbers that ask them, rather than by choosing random numbers, so practice goes to the facts a student most needs.
- Facts are chosen by weight, favoring facts least accurate, whether never answered, answered only a few times, or recently missed, and facts not answered for days.
- A question worked in columns chooses each column's fact from right to left, within the limits its exercise sets, such as how many columns may carry.
- Addition and multiplication facts are stored larger number first, and which way round to ask one is chosen separately.

### Keep exercises, lessons and tests separate
Exercises practice a skill, lessons teach one, and tests measure proficiency, so each is its own kind of activity rather than a variant of another.
- Code, URLs, data and documentation name each by its own term; what practices a skill is an exercise, never a lesson.
- Lessons and tests get their own definitions, pages and records when they are built, rather than reusing those of exercises.

### Value answers by each student's recent pace
Gold is paid so that a student earns a fixed amount per minute of practice before other factors, by valuing each answer from their own recent pace in the exercise, rather than by a formula meant to suit every exercise and student.
- Only a rolling average of each student's practice time an answer in each exercise is stored, not the answer times it comes from, and each answer updates it.
- Store prices are set in gold per minute of practice, which this keeps steady.

### Pay more for exercises a student has yet to master
Each exercise multiplies the gold it pays by how much of a challenge it is for the student, from the best level they have reached in it against their speed goal, and reaching a level awards gold once, so gold leads students on to harder exercises rather than rewarding easy ones.
- The best level reached is stored, unlike levels themselves, which are worked out from recent answers, so letting an exercise slip back never brings its bonus back.
- The multiplier is personal to each student, rather than a fixed difficulty rating for each exercise.
