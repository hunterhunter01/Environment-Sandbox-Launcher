# Architecture

## Data flow

```
argv ──cli::parse──► Config{allow, path, command}
                         │
 real environment ─snapshot (main.rs, read ONCE)─► EnvMap (parent)
                         │
 validator::validate_path_dirs(path)  ─► canonical, deduplicated, trusted dirs
 environment::build_environment(allow, dirs, parent) ─► EnvMap (child)
 validator::resolve_command(command[0], dirs) ─► ResolvedCommand{path, argv0}
 executor::run(resolved, args, env) ─► Outcome ─► exit code
```
Each arrow is a function whose inputs are explicit. Only `main.rs` touches the
real process environment, so every other module is deterministic and testable.

## Modules and responsibilities

| Module | Responsibility | Why separate |
|---|---|---|
| `cli` | Turn argv into a `Config`; no I/O beyond parsing | Parsing bugs cannot affect security checks |
| `validator` | Decide what is acceptable (names, dirs, executables) | All "is this safe?" logic in one auditable file |
| `environment` | Build the child's variable map | Pure function of (allow list, dirs, snapshot) |
| `executor` | Spawn and wait | The only module that starts a process |
| `risk` | Score an environment (bonus) | Independent of the launch path |
| `error` | Error enum, exit codes | One place defines user-visible failures |

## Key design decisions

1. **No shell, ever.** `Command::new(path).args(args)` builds `argv` directly;
   metacharacters are inert. Verified by tests that pass `$(id)`, backticks, `;`.
2. **`env_clear()` then `envs()`.** The child gets exactly the built map.
3. **We resolve the command ourselves** instead of letting `execvp` search, so
   the lookup order and the trust checks are ours, and the child's PATH can
   never influence which binary is chosen.
4. **Canonicalise, then use the canonical path** for PATH and for exec. A symlink
   swapped after validation no longer changes what runs (the *file* could still
   be swapped; see TOCTOU in security.md).
5. **`argv[0]` stays as the user typed it**, because multi-call binaries
   dispatch on it.
6. **Hand-written CLI parser** (about 80 lines) instead of `clap`: no
   dependency tree to audit, works with the old toolchain used for development.
7. **Fail closed, validate everything first.** One bad `--allow` entry aborts
   the run even if that variable is unset; nothing executes on any error.

## Test strategy

Library tests call the modules directly with temp directories; end-to-end tests
spawn the compiled binary (`CARGO_BIN_EXE_env-sandbox`) with a deliberately
hostile parent environment and check the child's actual `env` output.
