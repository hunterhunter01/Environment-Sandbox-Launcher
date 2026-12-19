# Security analysis

## Three distinct layers (do not confuse them)

1. **Environment restriction (implemented).** The child receives only allow-listed
   variables and a PATH we built. This removes inherited secrets and the
   environment-based code-injection vectors.
2. **Executable selection and validation (implemented).** Which file runs is
   decided from approved directories, and the file and its directories must not
   be modifiable by other users.
3. **Process isolation (NOT implemented).** Namespaces, seccomp, cgroups, chroot
   and privilege dropping would limit what the child can *do*. None are used.
   A malicious program started by `env-sandbox` can still read your files, use
   the network and kill your processes.

## Threat model

*Attacker:* controls some inherited environment variables, or can write to some
directories on the system, and wants code execution or data theft when the
launcher runs a trusted command. *Out of scope:* a malicious command itself,
kernel bugs, a root attacker.

| Threat | Mitigation | Residual risk |
|---|---|---|
| Env injection (`LD_PRELOAD`, `LD_LIBRARY_PATH`, `LD_AUDIT`, `LD_DEBUG`, `PYTHONPATH`, `BASH_ENV`, `BASH_FUNC_*`...) | Never copied: allow-list only, and deny list rejects them even if requested | Application-specific hook variables not on the list can be allowed by the user |
| Name smuggling (`A=B`, newline, NUL) | Strict `[A-Za-z_][A-Za-z0-9_]*`, max 255 chars | none known |
| Secret leakage | Default-deny | Values of allowed variables are passed as-is |
| PATH hijack via `.`, empty or relative entry | Entries must be absolute; empty/relative rejected | none known |
| PATH injection via `:` in an entry | `:` rejected, also after symlink resolution | none known |
| Path traversal (`..`) | Rejected in `--path` and in absolute commands | none known |
| Symlink attacks | Directories canonicalised; executables canonicalised and the *target* and its ancestors are permission-checked | Link target can change after the check (TOCTOU) |
| Untrusted permissions | Dir/file writable by group/other, or owned by a uid other than root/current user, rejected; every ancestor directory checked (sticky world-writable ancestors like `/tmp` tolerated) | ACLs and capabilities are not examined; strict policy rejects some legitimate setups |
| Execution outside approved dirs | Absolute commands accepted only if their canonical parent is approved; `./x`, `a/b` rejected | none known |
| Argument / shell injection | No shell; everything after `--` verbatim; options like `--help` after `--` reach the child | The *child* may itself interpret its arguments unsafely |
| Unexpected inheritance | `env_clear()` | cwd, fds 0-2, umask, rlimits, signal mask, uid/gid are inherited |

## TOCTOU (time-of-check to time-of-use)

Between `resolve_command` and `exec`, another user with write access to the
file's directory could replace the file. Mitigations used: strict directory
ownership/permission checks on the target and all ancestors (so replacing
requires privileges), and exec by canonical path. An attacker who *is* the
owner (or root) is out of scope. Test `file_replaced_after_validation_is_caught_at_exec`
shows the failure mode when the file disappears. **Eliminating the window**
needs `openat` + `fexecve` on a verified descriptor, which Rust's std does not
expose; this is listed as future work.

## Risk scoring (bonus)

See `src/risk.rs`. Weighted sum over deny-list hits and bad PATH entries,
capped at 100, mapped to Low/Medium/High/Critical. Useful to explain why
inheriting the environment is unsafe and to show that the sanitised
environment scores 0 (test `sanitised_environment_always_scores_zero`). The weights are
heuristic and unknown variables score 0.

## If real isolation were added

* **Namespaces** (`unshare`: user, mount, pid, net) hide host resources, but
  need `unsafe`/libc or a crate, unprivileged user namespaces may be disabled,
  and they are not a security boundary against kernel bugs.
* **seccomp-bpf** filters syscalls; a correct filter is workload-specific and
  easy to make too loose or to break the program.
* Neither is implemented here; claims of sandboxing must not be made for this tool.

## Verification status

All statements above about behaviour are backed by the 93 automated tests that
passed on the development machine (root, rustc 1.75, Ubuntu 24.04). Not tested:
other OSes/kernels, unprivileged execution, filesystems with ACLs, concurrent
attackers racing the TOCTOU window.

## GUI note

The optional egui front end (`env-sandbox-gui`) adds no security logic. It calls
`launcher::prepare` and `launcher::execute`; the GUI cannot start a process, pass
an environment variable, or alter PATH except through those functions, and a
test (`preset_cannot_override_security_restrictions`) checks that even a
hand-forged request containing `LD_PRELOAD` is rejected by the core. Logs store
variable names only. See `docs/gui.md`.
