#!/usr/bin/env python3
"""Use the system for a long time: every app opened and left, and a frozen one closed, in
each round. Free memory must not drift by a single page.

Usage: tools/soak-test.py aarch64|armv7 [--rounds N]     (run ./build.sh first)
"""
import argparse
import importlib.util
import os
import re
import sys
import tempfile
import time

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("ui_test", os.path.join(here, "ui-test.py"))
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)


def free_pages(m, t):
    """Open ABOUT, which prints the number, and leave it again."""
    before = m.serial().count(" free pages")
    t.open(ui.ABOUT)
    m.wait_line(" free pages", before + 1)
    pages = int(re.findall(r"about: (\d+) free pages", m.serial())[-1])
    t.leave(ui.ABOUT)
    return pages


def freeze_and_close(m, t):
    closed = f"launcher: ABOUT ended with {1 << 25}"
    before = m.serial().count(closed)
    t.open(ui.ABOUT)
    frozen = m.serial().count("about: freezing on purpose")
    m.tap(ui.FREEZE)
    m.wait_line("about: freezing on purpose", frozen + 1)
    m.point(*ui.middle(ui.HOME), True)
    m.wait_line(closed, before + 1)
    m.point(*ui.middle(ui.HOME), False)
    m.until("no home screen", ui.home_shown)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    p.add_argument("--rounds", type=int, default=20)
    a = p.parse_args()
    os.chdir(os.path.join(here, ".."))
    start = time.monotonic()
    with tempfile.TemporaryDirectory() as work:
        m = ui.Machine(a.arch, work)
        try:
            t = ui.Suite(m, None)
            m.wait_line("launcher: ready")
            m.until("no home screen", ui.home_shown)
            # The sample package, so that an installed app is used too.
            t.open(ui.SYSTEM)
            m.tap(ui.system_tab(ui.APPS))
            m.wait_line("system: showing apps")
            m.tap(ui.entry_button(0))
            m.tap(ui.answer_button(0))
            m.wait_line("system: install dice: done")
            t.leave(ui.SYSTEM)
            first = None
            for turn in range(a.rounds):
                for app in range(len(ui.NAMES)):
                    t.open(app)
                    t.leave(app)
                freeze_and_close(m, t)
                pages = free_pages(m, t)
                if first is None:
                    first = pages
                elif pages != first:
                    raise ui.Failure(f"round {turn + 1}: {pages} pages free, was {first}")
                t.healthy()
                print(f"round {turn + 1}: {pages} pages free", flush=True)
        except ui.Failure as e:
            print("FAIL", e)
            print(m.serial()[-3000:])
            sys.exit(1)
        finally:
            m.close()
    print(f"soak test ({a.arch}): {a.rounds} rounds passed in {time.monotonic() - start:.0f} s")


if __name__ == "__main__":
    main()
