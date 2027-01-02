#!/usr/bin/env python3
"""PHONE, MESSAGES, CONTACTS, first-boot setup and factory reset in QEMU against a simulated modem: this script plays the
modem on a virtio console, so every command the system sends can be checked.

No real modem, SIM or network is involved, and there is no sound.

Usage: tools/phone-test.py aarch64|armv7 [--shots DIR]     (run ./build.sh first)
"""
import argparse
import importlib.util
import os
import socket
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ui = load("ui-test")
lock = load("lock-test")
Failure = ui.Failure

# The same geometry as the three apps.
HALF = (ui.W - 50) // 2


def top(i):
    return (20 + i * (HALF + 10), ui.TOP + 12, HALF, 48)


def contact_box(i):
    return (20, ui.TOP + 76 + i * 72, ui.W - 40, 60)


def dial_key(label):
    i = (list("123456789*0#+") + ["DEL", "CONTACTS"]).index(label)
    w = (ui.W - 40) // 3
    return (20 + (i % 3) * w + 3, ui.TOP + 140 + (i // 3) * 70, w - 6, 62)


def action(i):
    return (20 + i * (HALF + 10), ui.TOP + 140 + 5 * 70 + 10, HALF, 64)


def contact_row(i):
    return (20, ui.TOP + 20 + i * 56, ui.W - 40, 48)


def message_row(i):
    return (20, ui.TOP + 80 + i * 56, ui.W - 40, 48)


DELETE = message_row(8)
SYSTEM_PAGE = (20, ui.TOP + 520, ui.W - 40, 56)
TO_BOX = (20, ui.TOP + 72, ui.W - 40, 52)


class Modem:
    """Enough of an AT modem in text mode for the three apps."""

    def __init__(self, path):
        self.heard = []
        self.sent = []  # (number, text) of messages sent
        self.inbox = {1: ("+254700000001", "OK"), 2: ("+254700111222", "see you at ten")}
        self.refuse = set()
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.connect(path)
        self.lock = threading.Lock()
        threading.Thread(target=self.serve, daemon=True).start()

    def say(self, *lines):
        with self.lock:
            self.sock.sendall("".join(f"\r\n{line}\r\n" for line in lines).encode())

    def serve(self):
        buffered, to = b"", None
        while True:
            try:
                got = self.sock.recv(4096)
            except OSError:
                return
            if not got:
                return
            buffered += got
            while True:
                end = b"\x1a" if to else b"\r"
                if end not in buffered:
                    break
                line, buffered = buffered.split(end, 1)
                line = line.decode("latin-1")
                if to:
                    self.sent.append((to, line))
                    to = None
                    self.say("+CMGS: 1", "OK")
                    continue
                self.heard.append(line)
                if line in self.refuse:
                    self.say("ERROR")
                elif line.startswith('AT+CMGS="'):
                    to = line.split('"')[1]
                    with self.lock:
                        self.sock.sendall(b"\r\n> ")
                else:
                    self.answer(line)

    def answer(self, line):
        if line == 'AT+CMGL="ALL"':
            lines = []
            for i, (sender, text) in sorted(self.inbox.items()):
                lines.append(f'+CMGL: {i},"REC READ","{sender}",,"27/01/02,10:00:00+12"\r\n{text}')
            self.say(*lines, "OK")
            return
        if line.startswith("AT+CMGD="):
            self.inbox.pop(int(line[8:]), None)
        self.say("OK")

    def wait(self, command, count=1):
        deadline = time.monotonic() + ui.PATIENCE
        while self.heard.count(command) < count:
            if time.monotonic() > deadline:
                raise Failure(f"the modem never heard {command!r}; it heard {self.heard}")
            time.sleep(0.1)


def start(arch, work, disk, modem=True):
    path = os.path.join(work, "modem.sock")
    extra = ()
    if modem:
        if os.path.exists(path):
            os.remove(path)
        extra = ("-chardev", f"socket,id=modem,path={path},server=on,wait=off",
                 "-device", "virtio-serial-device", "-device", "virtconsole,chardev=modem")
    m = ui.Machine(arch, work, disk, extra=extra)
    return m, Modem(path) if modem else None


def said(m, line, count=1):
    m.wait_line(line, count)


def contacts(t):
    m = t.m
    t.open(ui.CONTACTS)
    said(m, "contacts: 0 loaded")
    m.tap(top(0))
    m.tap(top(1))  # SAVE with nothing typed
    ui.type_text(m, "Asha")
    m.tap(contact_box(1))
    ui.type_text(m, "+254700111222")
    t.check("a contact is typed in", m.screen(), "contact-new.png")
    m.tap(top(1))
    said(m, "contacts: saved, 1 now")
    t.check("CONTACTS saves it", m.screen(), "contacts.png")
    t.leave(ui.CONTACTS)


def calls(t, modem):
    m = t.m
    t.open(ui.PHONE)
    said(m, "phone: ready")
    modem.wait("AT+CLIP=1")
    for k in "0712345678":
        m.tap(dial_key(k))
    m.tap(dial_key("9"))
    m.tap(dial_key("DEL"))
    t.check("PHONE dials what is typed", m.screen(), "dialler.png")
    m.tap(action(0))
    modem.wait("ATD0712345678;")
    said(m, "phone: calling")
    m.tap(dial_key("1"))  # the pad is shut while a call is on
    m.tap(action(1))
    modem.wait("ATH")
    said(m, "phone: hung up")
    t.check("a call is placed and ended")

    modem.say("RING", '+CLIP: "+254700111222",145')
    said(m, "phone: ringing")
    time.sleep(1.5)
    t.check("an incoming call shows who is ringing", m.screen(), "ringing.png")
    m.tap(action(0))
    modem.wait("ATA")
    said(m, "phone: answered")
    modem.say("NO CARRIER")
    said(m, "phone: call ended")
    t.check("it can be answered, and the far end can hang up")

    m.tap(dial_key("CONTACTS"))
    t.check("PHONE shows the saved contacts", m.screen(), "phone-contacts.png")
    m.tap(contact_row(0))
    m.tap(action(0))
    modem.wait("ATD+254700111222;")
    t.check("a contact can be called")
    t.leave(ui.PHONE)
    modem.wait("ATH", 2)
    t.check("leaving PHONE ends the call")


def messages(t, modem):
    m = t.m
    t.open(ui.MESSAGES)
    said(m, "messages: 2 listed")
    t.check("MESSAGES lists them, even one whose text is OK", m.screen(), "inbox.png")
    m.tap(message_row(0))
    t.check("a message opens", m.screen(), "message.png")
    m.tap(top(1))  # REPLY
    ui.type_text(m, "Yes, 10.")
    t.check("a reply is typed", m.screen(), "reply.png")
    m.tap(top(1))  # SEND
    said(m, "messages: sent")
    if modem.sent != [("+254700111222", "Yes, 10.")]:
        raise Failure(f"sent {modem.sent}")
    t.check("the reply reaches the modem exactly")

    m.tap(top(0))  # BACK
    m.tap(top(0))  # NEW
    m.tap(top(1))  # SEND with nothing typed
    said(m, "messages: not sent: NOT A VALID NUMBER OR TEXT")
    t.check("an empty message is not sent")
    m.tap(TO_BOX)
    ui.type_text(m, "0700;ATH")
    m.tap((20, ui.TOP + 134, ui.W - 40, 100))
    ui.type_text(m, "x")
    heard = len(modem.heard)
    m.tap(top(1))
    said(m, "messages: not sent: NOT A VALID NUMBER OR TEXT", 2)
    if len(modem.heard) != heard:
        raise Failure(f"something reached the modem: {modem.heard[heard:]}")
    t.check("a number cannot smuggle in a command")
    m.tap(top(0))

    modem.inbox[3] = ("+254722000000", "new one")
    modem.say('+CMTI: "SM",3')
    said(m, "messages: a new one arrived")
    said(m, "messages: 3 listed")
    t.check("an arriving message appears")
    m.tap(message_row(0))
    m.tap(DELETE)
    modem.wait("AT+CMGD=3")
    said(m, "messages: deleted")
    said(m, "messages: 2 listed", 2)
    t.check("a message can be deleted", m.screen(), "deleted.png")
    t.leave(ui.MESSAGES)


def run(arch, work, disk, shots):
    m, modem = start(arch, work, disk)
    t = ui.Suite(m, shots)
    try:
        said(m, "modem: serial channel found")
        said(m, "launcher: ready")
        m.until("no home screen", ui.home_shown)
        contacts(t)
        calls(t, modem)
        messages(t, modem)
        modem.refuse.add("ATD1;")
        t.open(ui.PHONE)
        m.tap(dial_key("1"))
        m.tap(action(0))
        said(m, "phone: could not call: THE MODEM REFUSED")
        t.check("a refused call is reported", m.screen(), "refused.png")
        t.leave(ui.PHONE)
        t.healthy()
    finally:
        m.close()
    m, _ = start(arch, work, disk, modem=False)
    t = ui.Suite(m, shots)
    try:
        said(m, "launcher: ready")
        m.until("no home screen", ui.home_shown)
        t.open(ui.CONTACTS)
        said(m, "contacts: 1 loaded")
        t.check("contacts survive a restart")
        t.leave(ui.CONTACTS)
        t.open(ui.PHONE)
        said(m, "phone: NO MODEM")
        t.check("without a modem PHONE says so", m.screen(), "no-modem.png")
        t.leave(ui.PHONE)
        t.open(ui.MESSAGES)
        said(m, "messages: NO MODEM")
        t.check("and so does MESSAGES")
        t.leave(ui.MESSAGES)
        t.healthy()
    finally:
        m.close()


def shipping(arch, work, shots):
    """The welcome screen, and erasing everything behind a PIN."""
    disk = os.path.join(work, "ship.img")
    with open(disk, "wb") as f:
        f.truncate(16 << 20)
    m, _ = start(arch, work, disk, modem=False)
    t = ui.Suite(m, shots)
    try:
        m.raw = True
        said(m, "launcher: first boot")
        said(m, "launcher: ready")
        time.sleep(1.5)
        t.check("a new phone shows the welcome screen", m.screen(), "welcome.png")
        m.tap(ui.SETUP)
        said(m, "launcher: started SETTINGS ")
        time.sleep(1)
        m.tap(ui.HOME)
        said(m, "launcher: SETTINGS ended with 0")
        t.check("settings can be set before starting")
        time.sleep(1)
        m.tap(ui.START)
        said(m, "launcher: setup finished")
        m.until("no home screen", ui.home_shown)
        t.check("START leads to the home screen")
        # Something of the user's to erase, and a PIN to guard it.
        t.open(ui.CONTACTS)
        m.tap(top(0))
        ui.type_text(m, "Bo")
        m.tap(contact_box(1))
        ui.type_text(m, "0722")
        m.tap(top(1))
        said(m, "contacts: saved, 1 now")
        t.leave(ui.CONTACTS)
        t.open(ui.SETTINGS)
        m.tap(lock.LOCK_PIN)
        time.sleep(0.5)
        m.tap(lock.item(0))
        lock.enter(m, "2468")
        lock.enter(m, "2468")
        said(m, "settings: PIN set")
        m.tap(lock.item(2))  # BACK, now that a PIN adds two items
        time.sleep(0.5)
        m.tap(SYSTEM_PAGE)
        time.sleep(0.5)
        t.check("SETTINGS offers update and erase", m.screen(), "system-page.png")
        m.tap(lock.item(0))
        said(m, "settings: update: COULD NOT INSTALL")
        t.check("an update without a boot disk is refused")
        m.tap(lock.item(1))
        time.sleep(0.5)
        lock.enter(m, "1111")
        said(m, "lock: wrong PIN, 1 in a row")
        if "erase: asked for" in m.serial():
            raise Failure("a wrong PIN erased the phone")
        t.check("erasing needs the right PIN", m.screen(), "erase-pin.png")
        welcomes = m.serial().count("launcher: first boot")
        lock.enter(m, "2468")
        said(m, "erase: asked for, restarting")
        said(m, "erase: done")
        said(m, "launcher: first boot", welcomes + 1)
        t.check("erasing ends at the welcome screen, with no PIN")
        time.sleep(1.5)
        m.tap(ui.START)
        said(m, "launcher: setup finished", 2)
        m.until("no home screen", ui.home_shown)
        t.open(ui.CONTACTS)
        said(m, "contacts: 0 loaded", 2)
        t.check("the contacts are gone")
        t.leave(ui.CONTACTS)
        t.healthy()
    finally:
        m.close()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    p.add_argument("--shots", help="directory for PNG screenshots")
    a = p.parse_args()
    if a.shots:
        a.shots = os.path.abspath(a.shots)
        os.makedirs(a.shots, exist_ok=True)
    os.chdir(os.path.join(HERE, ".."))
    with tempfile.TemporaryDirectory() as work:
        disk = os.path.join(work, "phone.img")
        with open(disk, "wb") as f:
            f.truncate(16 << 20)
        try:
            run(a.arch, work, disk, a.shots)
            shipping(a.arch, work, a.shots)
        except Failure as e:
            print("FAIL", e)
            log = os.path.join(work, "serial.log")
            if os.path.exists(log):
                with open(log, "rb") as f:
                    print(f.read().decode("utf-8", "replace")[-3000:])
            sys.exit(1)
    print(f"phone tests ({a.arch}): all passed")


if __name__ == "__main__":
    main()
