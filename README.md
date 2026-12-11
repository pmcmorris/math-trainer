# README

Math-Trainer is a web application designed to help students become faster and more comfortable at doing arithmetic in their head.
Drills are used to practice and evaluate skill level by tracking success and response speed metrics.
Some drills may even be adaptive and to direct students towards the aspects they need most.
The application also tracks the duration and frequency of each students practice sessions.

This repository contains the source files for building, testing, and deploying the web application.

## Building

Build any executables in the workspace

```
cargo build --workspace --bins
```

## Development

Run the server locally on a default port

```
cargo run --bin math-trainer
```

To run the server and have it automatically restart on code changes:

```
cargo binstall watchexec-cli
watchexec --restart -e rs,toml,js,css,sql -- cargo run --bin math-trainer
```

The server stores its data in the SQLite database `data/math-trainer.db` under the current directory, creating it and applying migrations at startup.
Use `--database <path>` to choose another file.

Register a student so they can be selected on the welcome page:

```
cargo run --bin math-trainer -- add-student erin Erin --born 2018-09
```

The birth year and month set the speed goal the student starts with; leave them out if they are not known.
Add `--hand left` for a left-handed student, which puts the number pad on the left of the question on short landscape screens; to change it later, use `set-hand`:

```
cargo run --bin math-trainer -- set-hand orion left
```

To set them for a student added without them, use `set-birth-month`:

```
cargo run --bin math-trainer -- set-birth-month erin 2018-09
```

To award a student gold, such as a bonus from a parent or teacher, with an optional note of why:

```
cargo run --bin math-trainer -- award-gold erin 2000 --note "tidied room"
```

To start over with a fresh database holding the test students, Orion among them left-handed, stop the server and run:

```
scripts/db-reset.sh
```

To see statistics without practicing by hand, fill the fresh database with a month of simulated practice for the test student Patrick:

```
scripts/db-simulate.sh
```

To record a single simulated exercise instead, see `cargo run --bin math-trainer -- simulate-exercise --help`.

## Quick Links

- [Product Design](docs/design.md)
- [Decision Record](docs/decisions.md)
- [Contributing Guide](docs/contributing.md)
- [Documentation Index](docs/index.md)