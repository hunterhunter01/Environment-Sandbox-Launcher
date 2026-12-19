# EnvSandbox GUI

Rust, `egui`/`eframe` 0.31, in `env-sandbox-gui/`. It is a client of the core
library (`env-sandbox`, path dependency); it never builds a process, an
environment or a PATH itself.

## Layout

```
env-sandbox-gui/src/
  main.rs            window + start-up options (--page, --run, --size)
  lib.rs
  runner.rs          worker thread around core launcher::execute (Stop, polling)
  models/
    configuration.rs Settings, Preset, LogEntry, argument splitter, UTC time
    store.rs         settings/presets/logs files (no serde), atomic writes
  gui/
    app.rs           shell: sidebar, routing, notices, persistence glue
    theme.rs         palette (light/dark), style, reusable widgets
    launch.rs        Launch page + LaunchState (form, validation, run state)
    presets.rs  logs.rs  settings.rs  about.rs  file_dialog.rs
```
(The suggested `core/` folder is the existing `env-sandbox` library one level
up; it was preserved rather than copied.)

## How a click reaches the core

| User action | What the GUI does | What decides |
|---|---|---|
| Add variable | `validator::ensure_allowed_name(name)` | core; refused names appear under "Rejected by the core" with the core's message |
| Add directory | `validator::validate_path_dir(raw)` | core |
| Typing in any field | `launcher::prepare()` on the current form (only when it changed) | core; fills the Security Overview |
| Run in Sandbox | `prepare()` again, then `Runner::start` -> `launcher::execute` on a worker thread | core |
| Stop | sets an atomic flag; `execute` kills the child | core |
| Load preset | every entry goes through the same two checks as typing | core |

`prepare()` returns one `Check` per step (allowlist, PATH, executable) with
`Passed` / `Failed` / `NotRun`. The GUI draws exactly that. "Environment
inheritance disabled" stays grey until a run has happened, because only then has
`env_clear()` been applied; the row then lists the variable names the child
received. Nothing is shown green in advance.

Execution never blocks the UI: stdout/stderr stream through channels while the
child runs, and the UI polls them each frame (about every 40 ms while running).

## Screens

| | |
|---|---|
| ![Launch](screenshots/launch.png) | ![Dark](screenshots/launch-dark.png) |
| ![Running](screenshots/running.png) | ![Stopped](screenshots/stopped.png) |
| ![Presets](screenshots/presets.png) | ![Logs](screenshots/logs.png) |
| ![Settings](screenshots/settings.png) | ![About](screenshots/about.png) |

These are real screenshots of the application running under a virtual X server
with software OpenGL, driven by simulated mouse and keyboard input.

## Presets, logs, settings

* Presets: built-in *Minimal*, *Standard*, *Custom* plus saved custom ones
  (variables, directories, optionally the command). Loading re-validates
  everything, so a preset containing `LD_PRELOAD` or `/tmp` loads with those
  entries listed as rejected.
* Logs: time (UTC), command, status, exit code, duration, **variable names only**.
  Values are never recorded. "Include arguments" can be turned off because
  arguments may hold secrets. Clearing asks for a second click.
* Settings: theme (light/dark workspace), default PATH directories (validated by
  the core), output wrapping/font/auto-scroll/clear-on-run, logging options.
* Files live in `$ENVSANDBOX_CONFIG_DIR`, else `$XDG_CONFIG_HOME/envsandbox`,
  else `~/.config/envsandbox` (tab-separated text, written atomically).

## Build and run

Needs Rust >= 1.85 (eframe 0.31 and its dependencies). On Debian/Ubuntu the
window needs the usual X11/Wayland and OpenGL runtime libraries
(`libx11-6 libxkbcommon0 libxkbcommon-x11-0 libgl1 libegl1 libwayland-client0
libxcursor1 libxrandr2 libxi6`, plus Mesa drivers on a machine without a GPU
driver, e.g. `libgl1-mesa-dri`).

```sh
cd env-sandbox-gui
cargo run --release
cargo run --release -- --page logs        # open on a page
cargo run --release -- --run              # run the default form once at start-up
```
If dependency resolution complains about newer Rust versions, keep the provided
`.cargo/config.toml` (MSRV-aware resolver); a recent stable toolchain via
`rustup` avoids the problem altogether.

## Tests

`cargo test` in `env-sandbox-gui/` (30 tests, no display needed): argument
splitter never expands `$VAR`, `$(...)`, globs; store round-trips and corrupt
files; logs hold names only; the runner runs, streams, and stops real
processes; `LaunchState` refuses dangerous variables and unsafe directories
through the core, a preset cannot override restrictions, real runs show the
sanitised environment, rejected launches execute nothing, Stop works, and
arguments can be hidden from logs.

## Honest limitations

* **Not tested:** other desktops/Wayland compositors, HiDPI scaling, real GPUs
  (screenshots used software rendering), native file managers (an in-app file
  browser is used instead), non-English input methods.
* The window layout was checked at 1240 px wide and 800-1240 px tall; below
  about 940 px of content width it switches to a single column but that
  narrow layout was not screenshot-tested.
* **Stop** kills only the started process (SIGKILL), not programs it launched.
  Output after Stop from a surviving grandchild is discarded after 0.5 s.
* Output shown in the window is capped (4 MiB captured per stream, the last
  200,000 characters displayed); control characters are replaced.
* Timestamps are UTC (no time-zone database is used).
* The GUI inherits all limits of the core: it is environment restriction, not
  process isolation.
