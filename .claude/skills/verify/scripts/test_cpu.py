#!/usr/bin/env python3
"""Tests for cpu.py: run `python3 -I test_cpu.py`."""
import os
import subprocess
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
import cpu  # noqa: E402


def spawn(shell):
    return subprocess.Popen(["sh", "-c", shell], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class Cpu(unittest.TestCase):
    def test_a_busy_grandchild_counts_for_its_ancestor(self):
        # sh starts python in the background, as `timeout` starts the app, which starts its helpers.
        p = spawn("python3 -c 'while True: pass' & wait")
        try:
            pct = cpu.measure(p.pid, 1.0)
            self.assertIsNotNone(pct)
            self.assertGreater(pct, 60)
            self.assertLess(pct, 130)
        finally:
            subprocess.run(["pkill", "-P", str(p.pid)], check=False)
            p.kill()
            p.wait()

    def test_an_idle_process_uses_next_to_nothing(self):
        p = spawn("sleep 5")
        try:
            pct = cpu.measure(p.pid, 0.5)
            self.assertIsNotNone(pct)
            self.assertLess(pct, 10)
        finally:
            p.kill()
            p.wait()

    def test_a_process_that_is_gone_has_no_reading(self):
        p = spawn("true")
        p.wait()
        self.assertIsNone(cpu.measure(p.pid, 0.1))

    def test_the_command_prints_one_number_and_fails_without_the_process(self):
        p = spawn("sleep 5")
        try:
            out = subprocess.run([sys.executable, "-I", os.path.join(HERE, "cpu.py"), str(p.pid), "0.2"], capture_output=True, text=True)
            self.assertEqual(out.returncode, 0)
            float(out.stdout)
        finally:
            p.kill()
            p.wait()
        gone = subprocess.run([sys.executable, "-I", os.path.join(HERE, "cpu.py"), str(p.pid), "0.2"], capture_output=True, text=True)
        self.assertEqual(gone.returncode, 1)
        self.assertEqual(gone.stdout, "")

    def test_a_name_with_spaces_and_parentheses_reads_right(self):
        line = "42 (a b) (c) S 7 42 42 0 -1 4194560 100 0 0 0 30 12 0 0 20 0 1 0 5 0 0 18446744073709551615"
        self.assertEqual(cpu.parse_stat(line), (7, 42))
        self.assertIsNone(cpu.parse_stat("no name here"))
        self.assertIsNone(cpu.parse_stat("1 (x) S 0"))


if __name__ == "__main__":
    unittest.main()
