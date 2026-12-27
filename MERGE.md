# Adding the boot layout and xtask

The zip holds only new and changed files, with paths from the repository root. The two old
linker scripts are replaced by `boot/linker.ld`, so remove them.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-xtask &&
cd void-os-xtask &&
git switch -c xtask &&
git rm -q boot/link-a32.ld boot/link-a64.ld &&
unzip -oq ../void-os-xtask.zip &&
git add -A &&
git commit -qm "Boot layout as lib, entry.S and dtb.rs; add cargo xtask" &&
git -c http.version=HTTP/1.1 push -u origin xtask
```
