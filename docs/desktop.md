# Native desktop app (`crates/naru-desktop`)

The GPUI app that will replace Naru.app (plan:
`~/.naru/workspace/reports/naru-gpui-native-plan.md`). A second workspace
member that the root `cargo build/test/clippy` never compiles
(`default-members`); every command here names it with `-p naru-desktop`.
macOS only.

```bash
scripts/dev-desktop.sh            # build (debug) and run on the dev env: ~/.naru-dev, serve :7771
cargo test -p naru-desktop        # headless; needs `cargo build --bin naru` first
scripts/desktop-check.sh          # the gate (docs/gates.md)
```

## Rules

- **The app calls the `core` function the CLI calls**, never HTTP, for
  everything in the db. A write side effect that lives only in an `api.rs`
  handler (seen: `update_task` → `dream_after_close`) moves into `core`, as
  its own task, before a screen relies on it. Recon every write path before
  porting a screen.
- **Only what stays in serve goes over HTTP** (`serve.rs`): live sessions,
  leases, pushes, listen, audio. The URL is `NARU_SERVE_URL`, else
  `http://127.0.0.1:7777`.
- **A debug build never runs on the real install** (`guard.rs`). It exits 1
  before opening anything when the db or the naru home it would open is (or
  is inside) `~/.naru`, `~/.mesa` or `~/Library/Application Support/{naru,mesa}`
  — compared with symlinks resolved (a dangling one included) and case
  ignored — or when the serve URL names port 7777. With nothing set both paths resolve to the real install, so
  that is refused too; so is a throwaway `NARU_DB` with no `NARU_HOME`. The
  data thread runs the same check before it opens the store. A release build
  is the real app and is not guarded.
- **Dependencies must not move naru's tree**: the lockfile is shared, so a
  new desktop dependency keeps `cargo tree -p naru -e normal,build --target
  all` byte-identical (use versions and features naru already has).

## Pieces (phase 2, naru task 2892)

| Module | What |
| --- | --- |
| `guard.rs` | The dev guard above. |
| `data.rs` | One thread (`naru-data`) owns the `Store` (`Store::open_default`); the UI sends it closures with `Data::call` and awaits the answer. It polls `PRAGMA data_version` (`Store::data_version`) every 500 ms and sends on `Changes` when **another** connection committed. The number does not move for the app's own writes: a screen that writes reloads itself. |
| `serve.rs` | `Serve::get` / `Serve::post`: blocking `ureq` (no default features, as `core::audio`), JSON in and out, serve's `error.message` in the error. Call it off the main thread. |
| `layout.rs` | `<naru home>/desktop/layout.json`: the screen to reopen (`dashboard` on the first launch ever), the window bounds, and a free-form `panels` map each screen fills. Missing or damaged = first-launch layout; saved by temp file + rename. The window's position and content size are saved whenever they change while it is windowed (not maximized or fullscreen) and used at the next launch, unless the saved rect is under 200 pt a side or touches no display, which opens it centered. |

## Tests

Headless tests use GPUI's `TestAppContext`; because the data thread is a real
thread, each calls `cx.executor().allow_parking()` first, and a test that
waits for data polls `run_until_parked` against a deadline. `tests/data.rs`
is the only test in its binary because it sets `NARU_DB` for the process.
