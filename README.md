# Environment Sandbox Launcher (`env-sandbox`)

A Linux command-line tool, written entirely in Rust (std only, zero runtime
dependencies), that runs a program with a **sanitized environment** and a
**restricted PATH**.

> **What this is not.** `env-sandbox` restricts the *environment* and the
> *choice of executable*. It does **not** isolate the process: the child still
> runs as your user with full file-system, network and process access. See
> [docs/security.md](docs/security.md).

## Problem statement

A child process inherits every variable of its parent. Some of those are
attack surface: `LD_PRELOAD` injects a shared library into almost every
program, `PYTHONPATH` makes Python import attacker code, `BASH_ENV` runs a file
in every non-interactive shell, and a `PATH` containing `.` or a writable
directory lets an attacker plant a fake `ls`. Secrets (`AWS_SECRET_*`, tokens)
leak the same way. `env-sandbox` removes all of this by default and lets you
opt in to exactly what the program needs.

## Architecture

```
src/
  main.rs         thin wrapper: parse -> validate -> build env -> resolve -> exec
  cli.rs          hand-written argument parser (everything after `--` is verbatim)
  validator.rs    names, deny list, PATH directory checks, command resolution
  environment.rs  allow-list copy + PATH construction (pure function of a snapshot)
  executor.rs     std::process::Command, env_clear(), exit code / signal mapping
  risk.rs         bonus: environment risk scoring
  error.rs        one error enum -> stable exit codes
gui/              optional Tkinter front end (Python; not security-critical)
tests/            93 automated tests (validator 39, environment+risk 24, execution 11, cli 19)
docs/             architecture.md, security.md
```
`src/lib.rs` is not in the original layout; it is required so integration tests
can call the modules. Details: [docs/architecture.md](docs/architecture.md).

## Build and install

Requires Rust >= 1.70 (developed and tested with rustc 1.75, Ubuntu 24.04).

```sh
cargo build --release          # binary: target/release/env-sandbox
sudo install -m 0755 target/release/env-sandbox /usr/local/bin/   # optional
```

## Usage

```sh
env-sandbox --allow HOME,LANG --path /usr/bin,/bin -- printenv
```

| Option | Meaning |
|---|---|
| `--allow A,B` | Variables to copy from the current environment. Repeatable. Optional. |
| `--path D1,D2` | Approved directories; PATH is built only from them. Repeatable. **Required.** |
| `--risk-report` | Print a risk score for the *current* environment and exit. |
| `-h`, `--help` / `-V`, `--version` | Help / version. |

Everything after `--` is the command and its arguments, passed verbatim.

Exit codes: the child's own code (or `128+N` if killed by signal `N`); `2` usage
error; `125` sandbox refused (validation failure); `126` not executable; `127`
not found.

### Demonstrations (real output, release build)

```console
$ HOME=/home/demo LANG=C.UTF-8 SECRET_TOKEN=hunter2 LD_LIBRARY_PATH=/nonexistent \
    env-sandbox --allow HOME,LANG --path /usr/bin,/bin -- printenv
HOME=/home/demo
LANG=C.UTF-8
PATH=/usr/bin                       # /bin is a symlink to /usr/bin, deduplicated
$ env-sandbox --allow HOME,LD_PRELOAD --path /usr/bin -- printenv      # exit 125
env-sandbox: error: refusing to allow dangerous variable "LD_PRELOAD"
$ env-sandbox --allow PATH --path /usr/bin -- printenv                 # exit 125
env-sandbox: error: variable "PATH" is managed by the launcher; use --path instead of --allow
$ env-sandbox --path ./bin -- ls                                       # exit 125
env-sandbox: error: rejected PATH entry "./bin": relative paths are not allowed
$ env-sandbox --path /tmp -- ls                                        # exit 125
env-sandbox: error: unsafe permissions on /tmp: writable by group or others (mode 1777)
$ env-sandbox --path /usr/bin -- /bin/../etc/passwd                    # exit 125
env-sandbox: error: /bin/../etc/passwd is not inside an approved --path directory
$ env-sandbox --path /usr/bin -- ./x                                   # exit 125
env-sandbox: error: command "./x" contains '/' but is not absolute; use a bare name or an absolute path
$ env-sandbox --path /usr/bin -- nothing-here                          # exit 127
env-sandbox: error: command "nothing-here" not found in any approved directory
$ env-sandbox --path /usr/bin -- echo '$(id); rm -rf / `id`'           # exit 0
$(id); rm -rf / `id`                # printed literally: no shell involved
$ env-sandbox --path /usr/bin -- sh -c 'kill -9 $$'                    # exit 137
env-sandbox: command terminated by signal 9
$ LD_PRELOAD=/x.so PATH=".:$PATH" env-sandbox --risk-report
Environment risk score: 78/100 (CRITICAL)
  +40  LD_PRELOAD: Critical severity variable is set
  +20  NODE_PATH: High severity variable is set
  +8   TMPDIR: Medium severity variable is set
  +10  PATH: relative entry "."
```

## Testing

```sh
cargo test
```
93 tests, all passing in 5 consecutive runs on the development machine
(rustc 1.75, run as root). They create throw-away directories with `tempfile`;
no test modifies the host. One test (executable owned by another uid) needs root
and prints "skipped" otherwise. Tests have **not** been run on other
distributions, kernels, or as an unprivileged user.

## GUI (optional, Python/Tkinter)

A small desktop front end in `gui/`. It is deliberately **not** security logic:
it only turns form fields into an argument list and runs the Rust binary with
`shell=False`. Every check (names, deny list, directories, command lookup) is
still done by the Rust core, so the GUI cannot weaken it.

```sh
cargo build --release                      # the GUI needs the binary
sudo apt install python3-tk                # Tkinter (Debian/Ubuntu), once
python3 gui/env_sandbox_gui.py
```

Fill in the allowed variables, approved directories and the command, then press
**Run in sandbox** (or Enter in the command box). The window shows the exact
command line executed, stdout and stderr in separate panes, and a green/red
status with the exit code. **Risk report** scores your current environment.
The **Presets** menu loads successful and rejected examples for demos.
On Windows use WSL 2 with Windows 11 (WSLg shows Linux windows); on a plain
terminal-only server there is no display, so use the CLI.

GUI tests (run the real binary, so build it first): `python3 -m unittest discover -s gui -v`
(10 tests). I also launched the window under a virtual display (Xvfb), ran a
successful and a rejected command through it, and inspected a screenshot.
Not tested: native Windows/macOS Tk, high-DPI scaling.

## Bonus feature implemented: risk scoring

`--risk-report` scores the inherited environment (weights: Critical 40, High 20,
Medium 8, each bad PATH entry 10, capped at 100). Algorithm, rationale and
limits are documented in `src/risk.rs` and `docs/security.md`.

## Security limitations (summary)

* Not an OS sandbox: no namespaces, seccomp, cgroups, chroot, or privilege drop.
* A TOCTOU window remains between validating and `exec`-ing the file.
* The deny list cannot know every application-specific hook variable.
* The working directory, open file descriptors, umask and resource limits are inherited.
* Strict permission policy: directories writable by group (e.g. Debian's
  `/usr/local/bin`, group `staff`) are rejected.

## Future improvements

Not implemented, deliberately: Linux namespaces (`unshare`) and seccomp (need
`unsafe`/libc or extra crates), SHA-256 executable pinning, command allow-listing
and audit logging, `fexecve`-based exec to close the TOCTOU window.

## License

MIT
