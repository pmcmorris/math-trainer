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

### Use Darkstar for reactive web UI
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

