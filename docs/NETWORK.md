# Networking

Works on QEMU's virtio network card. There is no Wi-Fi or mobile data yet.

## Parts

| Part | Where |
|---|---|
| Card driver | `kernel/src/drivers/virtio_net.rs` |
| ARP, IPv4, ping, UDP, DHCP, DNS, TCP client | `kernel/src/netstack.rs` (portable, host tested) |
| System calls 34 to 41 | `kernel/src/syscall/net.rs` |
| Sockets, HTTP and HTML for programs | `userspace/libos/src/{net,http,html}.rs` |

A program needs a handle with `RIGHT_NET`. Its sockets close when it ends.

## Using it

```
./run.sh aarch64 shell
> net
> ping 10.0.2.2
> fetch http://example.com/
> fetch http://example.com/ home/page.html
```

`10.0.2.2` is the computer running QEMU. `python3 tools/net-test.py aarch64` tests all of
this against a web server on that computer.

## Apps

- **BridgeLine** shows the text and links of `http://` pages and of `file:` pages, with
  history and eight bookmarks. A web page cannot link to a local file.
- **EXILE Store** reads a catalog and installs from it after showing the permissions.
- **Guardian** verifies installed packages and keeps an app off the network. The kernel
  then refuses that app, until it is allowed again.

These are new Rust programs named after apps in the EXILE-OS repository. No code was taken
from it. That repository has no ARC AI app to bring over.

## Limits

- No HTTPS, IPv6, listening sockets or manual address settings.
- The stack is polled from system calls, so nothing is received while no program asks.
- Traffic is not encrypted: do not type passwords into a page.
