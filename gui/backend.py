"""GUI back end: builds the env-sandbox command line and runs it.

SECURITY NOTE: this file contains NO security logic. Every check (variable
names, deny list, PATH directories, command resolution) is done by the Rust
binary. The GUI only turns form fields into argv entries and runs the binary
with shell=False, so nothing typed into the GUI is ever interpreted by a shell.
"""
import os
import shlex
import shutil
import subprocess
from dataclasses import dataclass
from typing import List, Optional

TIMEOUT_SECONDS = 30
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def find_binary() -> Optional[str]:
    """Locate the Rust binary: release build, debug build, then $PATH."""
    for rel in ("target/release/env-sandbox", "target/debug/env-sandbox"):
        p = os.path.join(ROOT, rel)
        if os.path.isfile(p) and os.access(p, os.X_OK):
            return p
    return shutil.which("env-sandbox")


def normalize_list(text: str) -> str:
    """Trim spaces around commas ("HOME, LANG" -> "HOME,LANG").

    Empty items are deliberately kept so the Rust core can reject them.
    """
    text = text.strip()
    if not text:
        return ""
    return ",".join(part.strip() for part in text.split(","))


def build_args(binary: str, allow: str, path: str, command: str) -> List[str]:
    """Return the argv list. Raises ValueError for unparsable quoting."""
    argv = [binary]
    allow = normalize_list(allow)
    path = normalize_list(path)
    if allow:
        argv += ["--allow", allow]
    if path:
        argv += ["--path", path]
    # shlex only SPLITS the text into words (so quotes group words). It does
    # not expand $VARS, globs, or $(...): the words go to execve unchanged.
    words = shlex.split(command)
    return argv + ["--"] + words


@dataclass
class Result:
    argv: List[str]
    stdout: str
    stderr: str
    code: int
    note: str = ""


def run_sandbox(binary: str, allow: str, path: str, command: str) -> Result:
    argv = build_args(binary, allow, path, command)
    try:
        p = subprocess.run(
            argv, capture_output=True, text=True, errors="replace",
            timeout=TIMEOUT_SECONDS, shell=False,
        )
        return Result(argv, p.stdout, p.stderr, p.returncode, explain(p.returncode))
    except subprocess.TimeoutExpired as e:
        out = e.stdout.decode(errors="replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
        err = e.stderr.decode(errors="replace") if isinstance(e.stderr, bytes) else (e.stderr or "")
        return Result(argv, out, err, -1, f"timed out after {TIMEOUT_SECONDS}s and was killed")


def run_risk_report(binary: str) -> Result:
    argv = [binary, "--risk-report"]
    p = subprocess.run(argv, capture_output=True, text=True, errors="replace",
                       timeout=TIMEOUT_SECONDS, shell=False)
    return Result(argv, p.stdout, p.stderr, p.returncode, explain(p.returncode))


def explain(code: int) -> str:
    if code == 0:
        return "success"
    if code == 2:
        return "usage error"
    if code == 125:
        return "REJECTED by the sandbox (nothing was executed)"
    if code == 126:
        return "command found but not executable"
    if code == 127:
        return "command not found"
    if code > 128:
        return f"child was killed by signal {code - 128}"
    return "child exited with an error"
