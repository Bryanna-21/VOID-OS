# Adding the drivers

The zip holds only new and changed files, with paths from the repository root. No files
are removed.

```sh
cd /c/Users/bryan/Downloads &&
git clone -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-drivers &&
cd void-os-drivers &&
git switch -c drivers &&
unzip -oq ../void-os-drivers.zip &&
git add -A &&
git commit -qm "Add drivers crate: PCIe, SD and UFS storage; flush writes" &&
git -c http.version=HTTP/1.1 push -u origin drivers
```
