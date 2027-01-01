#!/usr/bin/env python3
"""The network in QEMU, against a web server on this machine (10.0.2.2 to the guest):
the shell's commands, then BridgeLine, Store, Guardian and the launcher's search.

Usage: tools/net-test.py aarch64|armv7 [--shots DIR]     (run ./build.sh first)

Nothing leaves this machine. DNS is not exercised here, because QEMU passes it on to
whatever resolver the host has; the kernel's host tests cover it.
"""
import argparse
import http.server
import importlib.util
import os
import socket
import sys
import tempfile
import threading

here = os.path.dirname(os.path.abspath(__file__))


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(here, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ui = load("ui_test", "ui-test.py")
shell = load("shell_test", "shell-test.py")

CARD = ("-netdev", "user,id=n0", "-device", "virtio-net-device,netdev=n0")
LARGE = b"".join(b"line %05d of a large file\n" % i for i in range(4000))


def pages(arch):
    with open(f"dist/{arch}/user/dice.vpk", "rb") as f:
        package = f.read()
    html = b"<html><title>Start</title><body><a href='two.html'>NEXT PAGE</a></body></html>"
    two = b"<html><body><h1>Second</h1><p>You followed a link.</p></body></html>"
    catalog = f"dice|DICE|1|Roll a die|{arch}/dice.vpk\n".encode()
    return {
        "/a.txt": (b"hello from the host\n", "text/plain"),
        "/large.txt": (LARGE, "text/plain"),
        "/huge.bin": (bytes(300 * 1024), "application/octet-stream"),
        "/page.html": (html, "text/html"),
        "/two.html": (two, "text/html"),
        "/catalog.txt": (catalog, "text/plain"),
        f"/{arch}/dice.vpk": (package, "application/octet-stream"),
    }


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass  # the guest hangs up on a reply that is too large


def serve(files):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_):
            pass

        def reply(self, status, body=b"", headers=()):
            self.send_response(status)
            for name, value in headers:
                self.send_header(name, value)
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)
            self.close_connection = True

        def do_GET(self):
            if self.path == "/moved":
                self.reply(302, headers=[("Location", "/a.txt"), ("Content-Length", "0")])
            elif self.path == "/loop":
                self.reply(302, headers=[("Location", "/loop"), ("Content-Length", "0")])
            elif self.path == "/chunked":
                self.reply(200, b"6\r\nchunk \r\n5\r\nworks\r\n0\r\n\r\n",
                           [("Transfer-Encoding", "chunked")])
            elif self.path in files:
                body, kind = files[self.path]
                self.reply(200, body, [("Content-Type", kind), ("Content-Length", str(len(body)))])
            else:
                self.reply(404, b"no such page\n", [("Content-Length", "13")])

    server = Server(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


def console(arch, work, port):
    c = shell.Console(arch, work, CARD)
    base = f"http://10.0.2.2:{port}"

    def run(line, *wanted):
        c.type(line + "\r")
        c.expect("\n")
        out = c.expect("> ")
        shell.check(line.replace(str(port), "PORT"), all(w in out for w in wanted), out[-600:])

    # A port with nothing listening on it.
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        closed = s.getsockname()[1]
    try:
        c.expect("shell: recovery shell ready")
        c.expect("> ")
        run("net", "address 10.0.2.15 mask 255.255.255.0", "gateway 10.0.2.2", "mac 52:54:")
        run("ping 10.0.2.2", "10.0.2.2 answered in")
        run("ping", "which address?")
        run(f"fetch {base}/a.txt", "status 200, 20 bytes", "hello from the host")
        run(f"fetch {base}/moved", "status 200", "hello from the host")
        run(f"fetch {base}/loop", "too many redirects")
        run(f"fetch {base}/chunked", "status 200, 11 bytes", "chunk works")
        run(f"fetch {base}/large.txt home/large", f"{len(LARGE)} bytes", "saved as home/large")
        run("cat home/large", "line 00000 of", "line 03999 of")
        run(f"fetch {base}/huge.bin home/huge", "too large")
        run(f"fetch {base}/none home/x", "status 404", "not saved")
        run("cat home/x", "not found")
        run(f"fetch {base}/a.txt sys/shell", "system files are protected")
        run("fetch https://10.0.2.2/", "https is not supported")
        run(f"fetch http://10.0.2.2:{closed}/", "fetch: ")
        run("fetch ftp://10.0.2.2/", "not a web address")
        # Connections are given back: more requests than there are sockets.
        for _ in range(12):
            run(f"fetch {base}/a.txt", "status 200")
    finally:
        c.close()


def screens(arch, work, port, shots):
    disk = os.path.join(work, "net.img")
    with open(disk, "wb") as f:
        f.truncate(16 << 20)
    m = ui.Machine(arch, work, disk, extra=CARD)
    address = f"10.0.2.2:{port}"
    try:
        t = ui.Suite(m, shots)
        m.wait_line("launcher: ready")
        m.until("no home screen", ui.home_shown)

        def type_address(where):
            ui.type_text(m, where)
            m.tap(ui.note_key("\n"))

        address_field = (106, ui.TOP + 8, ui.W - 212, 44)
        back = (8, ui.TOP + 8, 90, 44)
        save = (ui.W - 98, ui.TOP + 8, 90, 44)
        first_line = (12, ui.TOP + 92, ui.W - 24, 26)

        t.open(ui.BRIDGELINE)
        m.wait_line("bridgeline: ready")
        m.tap(address_field)
        type_address(f"{address}/page.html")
        m.wait_line("bridgeline: shown http://10.0.2.2")
        t.check("BridgeLine loads a typed address", m.screen(), "bridgeline.png")
        m.tap(first_line)
        m.wait_line("/two.html lines")
        t.check("and follows a link", m.screen(), "bridgeline-link.png")
        m.tap(back)
        m.wait_line("bridgeline: shown http://10.0.2.2", 3)
        t.check("BACK returns to the page before")
        m.tap(save)
        m.wait_line("bridgeline: 1 bookmarks")
        t.check("a page can be bookmarked")
        t.leave(ui.BRIDGELINE)

        source = (20, ui.TOP + ui.BODY - 66, (ui.W - 60) // 2, 52)
        first_app = (20, ui.TOP + 100, ui.W - 40, 70)
        t.open(ui.STORE)
        m.wait_line("store: ready")
        t.check("Store shows the built-in catalog", m.screen(), "store.png")
        m.tap(source)
        type_address(f"{address}/catalog.txt")
        m.wait_line("store: catalog http://10.0.2.2")
        m.wait_line("store: 1 apps in the catalog", 2)
        m.tap(first_app)
        m.wait_line("store: offering dice version 1")
        t.check("it downloads an app and asks first", m.screen(), "store-offer.png")
        m.tap(source)  # INSTALL stands where SOURCE did
        m.wait_line("store: installed dice")
        t.check("and installs it from the web server", m.screen(), "store-installed.png")
        t.leave(ui.STORE)
        t.open(ui.DICE)
        t.check("the downloaded app runs")
        t.leave(ui.DICE)

        bridgeline_row = (20, ui.TOP + 130, ui.W - 40, 54)
        dice_row = (20, ui.TOP + 130 + 2 * 62, ui.W - 40, 54)
        verify = (20, ui.TOP + 310, ui.W - 40, 56)
        switch = (20, ui.TOP + 382, ui.W - 40, 56)
        previous = (20, ui.TOP + 454, ui.W - 40, 56)
        t.open(ui.GUARDIAN)
        m.wait_line("guardian: ready")
        t.check("Guardian lists what may use the network", m.screen(), "guardian.png")
        m.tap(dice_row)
        m.tap(verify)
        m.wait_line("guardian: dice is ")
        t.check("it verifies an installed app", m.screen(), "guardian-verify.png")
        m.tap(previous)
        m.tap(bridgeline_row)
        m.tap(switch)
        m.wait_line("guardian: bridgeline is kept off the network")
        t.check("it takes the network away from an app", m.screen(), "guardian-blocked.png")
        t.leave(ui.GUARDIAN)
        t.open(ui.BRIDGELINE)
        m.wait_line("launcher: bridgeline is kept off the network")
        m.tap(address_field)
        type_address(f"{address}/two.html")
        m.wait_line("bridgeline: failed: the network is not allowed")
        t.check("the kernel then refuses it", m.screen(), "bridgeline-blocked.png")
        t.leave(ui.BRIDGELINE)
        t.open(ui.GUARDIAN)
        m.tap(bridgeline_row)
        m.tap(switch)
        m.wait_line("guardian: bridgeline may use the network")
        t.leave(ui.GUARDIAN)
        t.open(ui.BRIDGELINE)
        m.tap(address_field)
        type_address(f"{address}/two.html")
        m.wait_line("/two.html lines", 2)
        t.check("and gets it back when allowed")
        t.leave(ui.BRIDGELINE)

        m.tap(ui.SEARCH_BAR)
        m.wait_line("launcher: searching")
        ui.type_text(m, "calc")
        t.check("the launcher searches as you type", m.screen(), "search.png")
        before = m.serial().count("launcher: started CALC ")
        m.tap((20, ui.TOP + 110, ui.W - 40, 42))
        m.wait_line("launcher: started CALC ", before + 1)
        t.check("and opens what was found")
        t.leave(ui.CALC)
        t.healthy()
    except ui.Failure:
        # What was on the screen when it went wrong; CI uploads the folder.
        if shots:
            ui.save_png(os.path.join(shots, "failure.png"), m.screen())
        raise
    finally:
        m.close()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    p.add_argument("--shots", help="directory for PNG screenshots")
    a = p.parse_args()
    os.chdir(os.path.join(here, ".."))
    if a.shots:
        os.makedirs(a.shots, exist_ok=True)
    port = serve(pages(a.arch))
    with tempfile.TemporaryDirectory() as work:
        try:
            console(a.arch, work, port)
            screens(a.arch, work, port, a.shots)
        except (ui.Failure, shell.Failure) as e:
            print("FAIL", e)
            log = os.path.join(work, "serial.log")
            if os.path.exists(log):
                with open(log, "rb") as f:
                    print(f.read().decode("utf-8", "replace")[-3000:])
            sys.exit(1)
    print(f"network tests ({a.arch}): all passed")


if __name__ == "__main__":
    main()
