# Changelog

## 0.1.0 (2026-12-24)

First release.

- `dump!`, `dump_json!`, `dd!` and `dumper!` (labels, colours, messages, `measure`).
- `dump-server` command: terminal, HTML file and JSON-lines output; `--only`, `--label`, `--grep` filters.
- Live browser viewer (`--web`): server-sent events, search, kind filter, pause, clear, editor links.
- Request context middleware, `scope` for jobs and commands, file/line/column, type, pid.
- Safe defaults: off outside debug, non-blocking sender, stderr or silent fallback.
- `queries` feature (`sqlite`, `postgres`, `mysql`): SQL query feed and laravel-query-detector findings.
- Test helpers: `capture`, `assert_no_dumps`, in-process `Server`.
