"""Tests for gui/backend.py. They run the real Rust binary (build it first)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import backend

BIN = backend.find_binary()


class ArgsTests(unittest.TestCase):
    def test_normalize(self):
        self.assertEqual(backend.normalize_list(" HOME , LANG "), "HOME,LANG")
        self.assertEqual(backend.normalize_list(""), "")
        self.assertEqual(backend.normalize_list("A,,B"), "A,,B")  # kept for Rust to reject

    def test_build_args(self):
        a = backend.build_args("/b", "HOME", "/usr/bin", "echo 'a b' $X")
        self.assertEqual(a, ["/b", "--allow", "HOME", "--path", "/usr/bin", "--", "echo", "a b", "$X"])

    def test_empty_allow_is_omitted(self):
        self.assertNotIn("--allow", backend.build_args("/b", "", "/usr/bin", "ls"))

    def test_bad_quoting_raises(self):
        with self.assertRaises(ValueError):
            backend.build_args("/b", "", "/usr/bin", "echo 'unterminated")

    def test_explain(self):
        self.assertIn("REJECTED", backend.explain(125))
        self.assertIn("signal 9", backend.explain(137))


@unittest.skipUnless(BIN, "build the Rust binary first: cargo build --release")
class EndToEndTests(unittest.TestCase):
    def test_sanitized_env(self):
        os.environ["HOME"] = "/home/guitest"
        os.environ["GUI_SECRET"] = "x"
        r = backend.run_sandbox(BIN, "HOME", "/usr/bin", "printenv")
        self.assertEqual(r.code, 0)
        self.assertEqual(sorted(r.stdout.split()), ["HOME=/home/guitest", "PATH=/usr/bin"])

    def test_dangerous_variable_rejected(self):
        r = backend.run_sandbox(BIN, "LD_PRELOAD", "/usr/bin", "printenv")
        self.assertEqual(r.code, 125)
        self.assertIn("LD_PRELOAD", r.stderr)
        self.assertEqual(r.stdout, "")

    def test_no_shell_injection(self):
        r = backend.run_sandbox(BIN, "", "/usr/bin", "echo '$(id); `whoami`'")
        self.assertEqual(r.stdout, "$(id); `whoami`\n")

    def test_signal_and_not_found(self):
        self.assertEqual(backend.run_sandbox(BIN, "", "/usr/bin", "sh -c 'kill -9 $$'").code, 137)
        self.assertEqual(backend.run_sandbox(BIN, "", "/usr/bin", "no-such-cmd").code, 127)

    def test_risk_report(self):
        r = backend.run_risk_report(BIN)
        self.assertEqual(r.code, 0)
        self.assertIn("Environment risk score", r.stdout)


if __name__ == "__main__":
    unittest.main()
