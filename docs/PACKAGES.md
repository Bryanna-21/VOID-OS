# App packages

`.vpk` stands for **VOID Package**, as `.apk` is Android's and `.ipa` is Apple's on iOS.

An app can be installed without rebuilding the OS. It comes as one `.vpk` file.

## Install and remove

On screen: SYSTEM, then APPS. Tap INSTALL, read what the app may do, and confirm. Tap REMOVE
to take it away. In the shell: `pkg`, `pkg install FILE`, `pkg remove NAME`.

A package file can sit anywhere the system can read, including a FAT32 or ext2 disk
(`mnt/diskN/...`). A sample is included: `sys/samples/dice.vpk`.

## The system's own apps

The launcher and the built-in apps are `.vpk` files too, inside the kernel image and written
to `sys/pkg/` at each start. They are marked as system packages: they cannot be removed, and
no other package may take their names. A system package that is not one of the built-in
images is installed only by a kernel built with a signing key, and only if signed with it.

## Make one

1. Write `userspace/apps/src/bin/<name>.rs` (see `dice.rs`). Take the handles with
   `libos::grants`: the screen first, then the app's own file if it asked for one, then all
   files if it asked for those.
2. `./build.sh`, which compiles every program in that folder.
3. Strip and pack it (`llvm-objcopy --strip-all`, then):

```sh
cargo xtask pack aarch64 name.elf name.vpk name LABEL 1 data
```

| Argument | Rule |
|---|---|
| name | `a-z 0-9 -`, up to 15; identifies the app |
| LABEL | `A-Z 0-9 -` and spaces, up to 11; shown on screen |
| version | a number from 1; a lower one never replaces a higher one |
| `data` | the app keeps one file, `data/<name>` |
| `files` | the app may read and change every file outside `sys/` |
| `net` | the app may use the network, unless Guardian keeps it off |

A package is for one processor: pack `aarch64` and `armv7` separately.

## Signing

By default the kernel checks that a package is undamaged, **not who made it**. To install
only your own packages:

```sh
openssl genpkey -algorithm ed25519 -out app-key.pem
VOID_PACKAGE_KEY=$(cargo xtask appkey app-key.pem) VOID_SIGNING_KEY=app-key.pem ./build.sh
cargo xtask pack aarch64 name.elf name.vpk name LABEL 1 data --key app-key.pem
```

Keep `app-key.pem` private and out of the repository. A kernel built this way also refuses to
start packages installed earlier without a signature. The signature covers the whole header,
so an app cannot be given more permissions after it is signed.

## What the kernel does

- Only the kernel writes under `sys/pkg/`, and only for a caller with the `SYSTEM` right.
- The checksum, processor and signature are checked at install and again at every start.
- An update is written beside the old version first. Removing an app also removes its file.

## Limits

- Four installed apps at once: that is what the home screen has room for.
- No dependencies and no list of revoked keys. EXILE Store installs from a catalog
  (`name|LABEL|version|summary|location` to a line) on this machine or an http server.
- One signing key, fixed when the kernel is built.
- An app is one program. There are no icons, translations or other bundled files.
- A power cut during an update can leave the app missing; install it again.
