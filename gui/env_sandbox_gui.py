#!/usr/bin/env python3
"""Tkinter front end for env-sandbox. Run:  python3 gui/env_sandbox_gui.py"""
import os
import shlex
import queue
import threading
import tkinter as tk
from tkinter import filedialog, messagebox, ttk

import backend

PRESETS = {
    "Sanitized env (printenv)": ("HOME,LANG", "/usr/bin,/bin", "printenv"),
    "Dangerous variable (rejected)": ("HOME,LD_PRELOAD", "/usr/bin", "printenv"),
    "Relative PATH (rejected)": ("", "./bin", "ls"),
    "World-writable dir (rejected)": ("", "/tmp", "ls"),
    "Command outside PATH (rejected)": ("", "/usr/bin", "/etc/passwd"),
    "Shell injection attempt (inert)": ("", "/usr/bin", "echo '$(id); `whoami`'"),
    "Killed by signal": ("", "/usr/bin", "sh -c 'kill -9 $$'"),
}


class App(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title("Environment Sandbox Launcher")
        self.geometry("820x640")
        self.minsize(640, 520)
        self.binary = backend.find_binary()
        self.results = queue.Queue()  # worker threads -> main thread
        self._build()
        self.after(50, self._poll)

    # ---- layout -----------------------------------------------------
    def _build(self):
        pad = {"padx": 8, "pady": 4}
        top = ttk.Frame(self)
        top.pack(fill="x", **pad)
        ttk.Label(top, text="Binary:").pack(side="left")
        self.bin_var = tk.StringVar(value=self.binary or "(not found - build it or Browse)")
        ttk.Entry(top, textvariable=self.bin_var).pack(side="left", fill="x", expand=True, padx=6)
        ttk.Button(top, text="Browse...", command=self.browse).pack(side="left")

        form = ttk.LabelFrame(self, text="Sandbox settings")
        form.pack(fill="x", **pad)
        form.columnconfigure(1, weight=1)
        self.allow_var = tk.StringVar(value="HOME,LANG")
        self.path_var = tk.StringVar(value="/usr/bin,/bin")
        self.cmd_var = tk.StringVar(value="printenv")
        rows = [
            ("Allowed variables (--allow):", self.allow_var, "comma-separated, e.g. HOME,LANG"),
            ("Approved directories (--path):", self.path_var, "comma-separated absolute dirs (required)"),
            ("Command and arguments:", self.cmd_var, "quotes group words; no shell is used"),
        ]
        for i, (label, var, hint) in enumerate(rows):
            ttk.Label(form, text=label).grid(row=i * 2, column=0, sticky="w", padx=8, pady=(6, 0))
            e = ttk.Entry(form, textvariable=var)
            e.grid(row=i * 2, column=1, sticky="ew", padx=8, pady=(6, 0))
            ttk.Label(form, text=hint, foreground="#666").grid(
                row=i * 2 + 1, column=1, sticky="w", padx=8)
            if var is self.cmd_var:
                e.bind("<Return>", lambda _e: self.run())

        bar = ttk.Frame(self)
        bar.pack(fill="x", **pad)
        self.run_btn = ttk.Button(bar, text="Run in sandbox", command=self.run)
        self.run_btn.pack(side="left")
        ttk.Button(bar, text="Risk report of my environment", command=self.risk).pack(side="left", padx=6)
        ttk.Button(bar, text="Clear", command=self.clear).pack(side="left")
        ttk.Label(bar, text="Presets:").pack(side="left", padx=(16, 4))
        self.preset = ttk.Combobox(bar, values=list(PRESETS), state="readonly", width=32)
        self.preset.pack(side="left")
        self.preset.bind("<<ComboboxSelected>>", self.apply_preset)

        self.status = tk.StringVar(value="Ready.")
        self.status_lbl = tk.Label(self, textvariable=self.status, anchor="w",
                                   relief="sunken", bg="#eeeeee", padx=8)
        self.status_lbl.pack(fill="x", **pad)

        ttk.Label(self, text="Command line that was executed (no shell):").pack(anchor="w", padx=8)
        self.cmdline = tk.Text(self, height=2, wrap="word", state="disabled", bg="#f7f7f7")
        self.cmdline.pack(fill="x", padx=8, pady=(0, 4))

        panes = ttk.PanedWindow(self, orient="vertical")
        panes.pack(fill="both", expand=True, **pad)
        self.out = self._text_pane(panes, "stdout")
        self.err = self._text_pane(panes, "stderr / sandbox errors", fg="#a00000")

        note = ("Note: this checks the ENVIRONMENT and EXECUTABLE only. "
                "It is not process isolation (no namespaces/seccomp).")
        ttk.Label(self, text=note, foreground="#666").pack(anchor="w", padx=8, pady=(0, 6))

    def _text_pane(self, panes, title, fg="black"):
        frame = ttk.LabelFrame(panes, text=title)
        panes.add(frame, weight=1)
        text = tk.Text(frame, height=6, wrap="none", fg=fg, state="disabled")
        sb = ttk.Scrollbar(frame, command=text.yview)
        text.configure(yscrollcommand=sb.set)
        sb.pack(side="right", fill="y")
        text.pack(fill="both", expand=True)
        return text

    # ---- helpers ----------------------------------------------------
    @staticmethod
    def _set(widget, content):
        widget.configure(state="normal")
        widget.delete("1.0", "end")
        widget.insert("1.0", content)
        widget.configure(state="disabled")

    def current_binary(self):
        b = self.bin_var.get().strip()
        if not b or not os.path.isfile(b) or not os.access(b, os.X_OK):
            messagebox.showerror("Binary not found",
                                 "Build the project first:\n\n  cargo build --release\n\n"
                                 "or use Browse... to select the env-sandbox binary.")
            return None
        return b

    def browse(self):
        p = filedialog.askopenfilename(title="Select env-sandbox binary")
        if p:
            self.bin_var.set(p)

    def apply_preset(self, _event=None):
        allow, path, cmd = PRESETS[self.preset.get()]
        self.allow_var.set(allow)
        self.path_var.set(path)
        self.cmd_var.set(cmd)

    def clear(self):
        for w in (self.out, self.err, self.cmdline):
            self._set(w, "")
        self._status("Ready.", "#eeeeee")

    def _status(self, text, color):
        self.status.set(text)
        self.status_lbl.configure(bg=color)

    # ---- actions ----------------------------------------------------
    def run(self):
        binary = self.current_binary()
        if not binary:
            return
        try:
            backend.build_args(binary, self.allow_var.get(), self.path_var.get(), self.cmd_var.get())
        except ValueError as e:
            messagebox.showerror("Cannot parse command", f"Check your quotes:\n{e}")
            return
        self._busy(True)
        args = (binary, self.allow_var.get(), self.path_var.get(), self.cmd_var.get())
        threading.Thread(target=self._worker, args=(backend.run_sandbox, args), daemon=True).start()

    def risk(self):
        binary = self.current_binary()
        if not binary:
            return
        self._busy(True)
        threading.Thread(target=self._worker, args=(backend.run_risk_report, (binary,)), daemon=True).start()

    def _worker(self, fn, args):
        # Runs in a thread: never touch Tk widgets here, only post to the queue.
        try:
            self.results.put(("ok", fn(*args)))
        except Exception as e:
            self.results.put(("error", str(e)))

    def _poll(self):
        """Main-thread poll: the only place worker results reach the widgets."""
        try:
            while True:
                kind, payload = self.results.get_nowait()
                if kind == "ok":
                    self._show(payload)
                else:
                    self._busy(False)
                    self._status("Error", "#ffc9c9")
                    messagebox.showerror("Error", payload)
        except queue.Empty:
            pass
        self.after(50, self._poll)

    def _busy(self, busy):
        self.run_btn.configure(state="disabled" if busy else "normal")
        if busy:
            self._status("Running...", "#fff3b0")

    def _show(self, res):
        self._busy(False)
        self._set(self.cmdline, " ".join(shlex.quote(a) for a in res.argv))
        self._set(self.out, res.stdout)
        self._set(self.err, res.stderr)
        color = "#c8f7c8" if res.code == 0 else "#ffc9c9"
        self._status(f"Exit code {res.code}: {res.note}", color)


if __name__ == "__main__":
    App().mainloop()
