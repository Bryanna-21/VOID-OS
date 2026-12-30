# Adding app packages

The zip holds every new and changed file since the `system` branch.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b system https://github.com/Bryanna-21/VOID-OS.git void-os-packages &&
cd void-os-packages &&
git switch -c packages &&
unzip -oq ../void-os-packages.zip &&
git add -A &&
git update-index --chmod=+x tools/package-test.py &&
git commit -qm "App packages: install, update, remove and signature checks" &&
git -c http.version=HTTP/1.1 push -u origin packages
```

Merge `system` into `nebula-kernel-0.2.0` first if you have not, then open a pull request
from `packages`.
