# Contributing

## Build and test

```powershell
cd app
cargo test --release
cargo build --release
```

The binary is `app/target/release/Claude-rustify` (`.exe` on Windows); the installer names it `Rustify`. The first build
takes 6 to 10 minutes on a Ryzen 5 5600X.

- You need [Rust](https://rustup.rs), and on Windows the Visual Studio C++ Build Tools, which rustup offers to install.
- The Rust version is pinned in `app/rust-toolchain.toml`; rustup installs it on the first build.
- macOS needs Xcode and its Metal Toolchain (`xcodebuild -downloadComponent MetalToolchain`).
- `librespot-core` 0.8.0 needs `vergen` 9.0.6. If an update breaks its build: `cargo update -p vergen --precise 9.0.6`.

## Before you run it

- Use your own Spotify developer app. `RUSTIFY_CLIENT_ID` overrides the Client ID saved in the app. Never commit a Client Secret or a token.
- Spotify blocks a developer app for hours after too many Web API calls. For UI work run with `RUSTIFY_OFFLINE=1`
  (no Web API calls; cached data and playback still work). Every online launch costs a few calls.
- To see first-run setup or test it, set `RUSTIFY_DATA_ROOT` to an empty folder: settings, cache, player, player key and
  stored sign-ins then stay out of your real ones.
- Closing Rustify also closes the Soloist it started (a Job Object on Windows, a small shell watcher on macOS).

## Code rules

- Working first, then good, then fast, then clean.
- No repeated code: one shared helper, style token or component, used everywhere. Search before you write one.
- Comments only in config files; elsewhere names do the explaining. A comment says what code does now, never its
  history.
- No filler code, no wrapper that adds nothing, no check for a case that cannot happen.
- Non-trivial logic comes with a small test (`cargo test`). Write the failing test first.
- Flat colours, no gradients or glows. Never cut text (no ellipsis or clamps); long names wrap.
- Actions answer at once: change the UI first, let the server confirm or put it back with the reason.
- Motion uses transforms and springs; selection travels to the new item.

## Release

1. Raise `version` in `app/Cargo.toml`, run `cargo check`, and write `docs/release-notes.md`.
2. Merge to `main`, then push a tag with the same number, for example `v0.1.0`.
3. GitHub tests and builds both downloads and makes a draft release. Try the files, then press **Publish release**.

To build the Windows installer on your own PC, install [Inno Setup 6](https://jrsoftware.org/isdl.php), then run from
the repository root after `cargo build --release`:

```powershell
python packaging\notices.py x86_64-pc-windows-msvc dist\THIRD-PARTY.txt
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /DVersion=0.1.0 packaging\windows.iss
```

## Commits

- Short subject in the imperative ("Read the Client ID from RUSTIFY_CLIENT_ID"), body says why and what was checked,
  plainly what was not.
- Anonymise any captured Spotify JSON (names, ids, pictures) before committing it as a fixture.
- `soloist/` (Spotify's binary) and `target/` are never committed.

## Where things are

| Area | Files |
|---|---|
| Window, panels, pages | `app/src/ui/` (`shell.rs`, `side.rs`, `pages.rs`, `library.rs`, `player_bar.rs`, `hero.rs`) |
| Backend thread, requests and messages | `app/src/backend.rs` |
| Web API | `app/src/web_api/` |
| Soloist player | `app/src/player/` |
| Held queue (reorderable) | `app/src/queue.rs` |
| Disk cache | `app/src/cache.rs` |
| Jam and similar songs | `app/src/jam/` |
| First-run setup and its commands | `app/src/setup.rs`, `app/src/ui/setup.rs` |
| Installer and Mac package | `packaging/` |
| Speed and memory check | `tools/measure.ps1` |

Open work is tracked in GitHub issues.
