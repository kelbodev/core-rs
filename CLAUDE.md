# Kelbo 3 (core-rs) — notes for Claude Code

The core of Kelbo rewritten in Rust. Read before changing code:
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — target, what stays the same, processes
- [docs/NODE-HOST.md](docs/NODE-HOST.md) — protocol with the Node.js process running JavaScript extensions
- [ROADMAP.md](ROADMAP.md) — milestones and task status
- The extension contract started as `docs/EXTENSIONS.md` of Kelbo 2 (`kelbodev/kelbo`). The extensions are duplicated and each line goes its own way: Kelbo 2's (kelbo-extensions) stay web, Kelbo 3's (extensions-rs) need no compatibility with Kelbo 2 and move to the native interface ([docs/NATIVE-UI.md](docs/NATIVE-UI.md)) instead of carrying both. Kelbo 2 is likely to be abandoned: do not design for it.

## Working rules

- Same rules as Kelbo 2: commit messages in Italian; ROADMAP, README, CHANGELOG and docs in English; UI text only in the catalogs (`public/core/i18n/<lang>.json`, Italian is the source); API errors `{ error, code, params }` with the message in `errors.<name>` of the catalogs.
- Compatibility first: the HTTP API, `config.json` and the vault stay readable and writable by Kelbo 2. A change that breaks that is a decision, not a side effect. Kelbo 3 has its own folder (`~/.kelbo3`, same formats as Kelbo 2's `~/.kelbo`, which it copies at the first start and never changes) and its own extension catalog (`installable/` of extensions-rs; kelbo-extensions is Kelbo 2's).
- At the end of every roadmap task: mark it `[x]` in ROADMAP.md, commit, push.
- `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` before every commit.
- Validate every value that reaches a command or a path; never modify the user's `config.json` in tests (temporary config with `KELBO_CONFIG`).
