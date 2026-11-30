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
watchexec --restart -e rs,toml,js,css -- cargo run --bin math-trainer
```

## Quick Links

- [Product Design](docs/design.md)
- [Decision Record](docs/decisions.md)
- [Contributing Guide](docs/contributing.md)
- [Documentation Index](docs/index.md)