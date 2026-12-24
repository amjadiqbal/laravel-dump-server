# laravel-dump-server

[![crates.io](https://img.shields.io/crates/v/laravel-dump-server.svg)](https://crates.io/crates/laravel-dump-server)
[![docs.rs](https://img.shields.io/docsrs/laravel-dump-server)](https://docs.rs/laravel-dump-server)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE-MIT)

`dump!` and `dd!` for [Laravel Rust](https://laravel.com/rust), sent to a dump server instead of
your responses. Watch dumps in a coloured terminal, a self-contained HTML file, JSON lines, or a
**live browser viewer** with search and filters. Each dump shows its request, file and line.

A community port of [beyondcode/laravel-dump-server](https://github.com/beyondcode/laravel-dump-server),
following Symfony VarDumper's `server:dump`. Not affiliated with Laravel, Beyond Code or Symfony.

## Quick start

```rust
providers.add(laravel_dump_server::DumpServerServiceProvider);   // src/app.rs

let user = dump!(User::find(id).await?);                        // returns the value, like dbg!
dumper!().label("cart").color(Color::Red).json(&cart);          // labels, colours, JSON trees
let posts = dumper!().measure("posts", Post::all()).await;      // timings
dd!(order);                                                     // dump, then stop
```

```sh
cargo add laravel-dump-server
cargo run -- dump-server --web        # terminal + live viewer on http://127.0.0.1:9913
```

## Why

Laravel Rust 0.5 has no `dump()` or `dd()`. `dbg!` writes to the server's stderr, mixed with logs,
with no request and no way to search. This crate gives you the Laravel workflow: dump anywhere,
watch everything in one place, and the app never waits for the viewer.

## Features

- **Macros.** `dump!(a, b)` returns its values like `dbg!`. `dump_json!` sends any `Serialize`
  value as a tree. `dd!` dumps, waits until the server has the dump, then stops. `dumper!()` adds
  labels, colours (`Red`, `Green`, `Blue`, `Yellow`, `Purple`, `Gray`), messages and `measure`.
- **Context.** The middleware groups dumps by request (`GET /posts #12`). Wrap jobs and commands in
  `scope("job", "SendInvoice", work)`. Every dump has file, line, column, type, time and pid.
- **Server outputs.** `--format=cli` (coloured), `--format=html --output dumps.html` (one page that
  keeps growing), `--format=json` (pipe to `jq`). Filters: `--only=dump,query`, `--label=cart`,
  `--grep=invoice`.
- **Live viewer.** `--web` serves a page that streams dumps (server-sent events), with search,
  kind filter, pause, clear and **open-in-editor** links (`DUMP_SERVER_EDITOR=vscode`, `cursor`,
  `zed`, `phpstorm`, `idea`, `sublime`, or your own template).
- **Query feed** (`--features sqlite|postgres|mysql`). Every SQL query and its time, plus the
  [`laravel-query-detector`](https://crates.io/crates/laravel-query-detector) findings for each
  request (N+1, duplicates, slow queries, budget).
- **Safe by default.** Off unless `APP_DEBUG` (or `DUMP_SERVER_ENABLED=true`). When disabled the
  value isn't even formatted. A background thread sends the dumps, so the request never waits. No
  server running? Dumps go to stderr (`DUMP_SERVER_FALLBACK=stderr`) or nowhere (`none`).
- **Test helpers.** `capture(fut)` returns the dumps instead of sending them.
  `assert_no_dumps(fut)` fails a test when a stray `dump!` is left in. `Server::bind("127.0.0.1:0")`
  runs a real server in a test.

## How it compares

| | this crate | beyondcode dump-server | Symfony `server:dump` | Spatie Ray | Herd dumps | Telescope | `dbg!` |
|---|---|---|---|---|---|---|---|
| Free, open source | ✅ | ✅ | ✅ | app paid | Herd Pro | ✅ | ✅ |
| Laravel Rust | ✅ | PHP | PHP | Rust client | PHP | PHP | ✅ |
| Separate window, response untouched | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | stderr |
| Request context, file:line | ✅ | ✅ | ✅ | ✅ | ✅ | partial | file:line |
| HTML file output | ✅ | ✗ | ✅ | ✗ | ✗ | ✗ | ✗ |
| Live browser viewer | ✅ | ✗ | ✗ | desktop app | desktop app | ✅ | ✗ |
| Search, filters | ✅ | ✗ | ✗ | ✅ | ✅ | ✅ | ✗ |
| Labels, colours, timings | ✅ | ✗ | ✗ | ✅ | ✗ | ✗ | ✗ |
| Open in editor | ✅ | ✗ | ✗ | ✅ | ✅ | ✗ | ✗ |
| Queries + N+1 findings | ✅ | ✗ | ✗ | queries | queries | queries | ✗ |
| Returns the value | ✅ | ✗ | ✗ | ✗ | ✗ | ✗ | ✅ |
| Test capture, no-stray-dumps check | ✅ | ✗ | ✗ | fake | ✗ | ✗ | ✗ |

Where others are bigger: Ray and Herd are polished desktop apps with many more payload types
(mail, events, cache, models) and the Ray client works in any Rust program. Telescope stores
history in a database. This crate keeps the last 2000 dumps in memory only.

## Configuration

| Variable | Default | |
|---|---|---|
| `DUMP_SERVER_ENABLED` | `APP_DEBUG` | send dumps at all |
| `DUMP_SERVER_HOST` / `DUMP_SERVER_PORT` | `127.0.0.1` / `9912` | where the server listens |
| `DUMP_SERVER_FALLBACK` | `stderr` | `stderr` or `none` when no server runs |
| `DUMP_SERVER_VIEWER_PORT` | `9913` | port for `--web` |
| `DUMP_SERVER_EDITOR` | unset | editor for file links |
| `DUMP_SERVER_QUERIES` / `DUMP_SERVER_FINDINGS` | `true` | query feed parts (`queries` feature) |

Command options: `--host`, `--port`, `--format`, `--output`, `--web`, `--web-port`, `--only`,
`--label`, `--grep`, `--editor`, `--no-color` (or `NO_COLOR`).

The server and viewer bind to `127.0.0.1` by default. Dumps can contain secrets: don't expose
them on a public interface.

## Tests

```rust
let (posts, dumps) = laravel_dump_server::capture(list_posts()).await;
assert_eq!(dumps[0].label.as_deref(), Some("posts"));

laravel_dump_server::assert_no_dumps(checkout()).await;   // CI guard against stray dumps
```

Dumps are tracked per Tokio task: work moved to another task with `tokio::spawn` keeps no request
context unless you wrap it in `scope`.

## Support

### Custom Development
[Hire me on Upwork](https://www.upwork.com/freelancers/amjadkhatri) for:
- Package integration
- Custom feature development
- Technical consultation
- Project implementation

### Community Support
- [Discord Community](https://discord.com/channels/1352854772859932702/1352854916690874388)
- [GitHub Issues](https://github.com/amjadiqbal/laravel-dump-server/issues)

For priority support and enterprise solutions, please reach out via Upwork for direct assistance.

## Credits

- [Beyond Code](https://github.com/beyondcode) for the original
  [laravel-dump-server](https://github.com/beyondcode/laravel-dump-server) (MIT), and the
  [Symfony](https://symfony.com) VarDumper team for `server:dump`. This crate is a separate Rust
  implementation of the same idea; no PHP code was copied.
- [Amjad Iqbal](https://github.com/amjadiqbal)

## License

MIT. See [LICENSE-MIT](LICENSE-MIT), which keeps Beyond Code's and Symfony's copyright notices.
