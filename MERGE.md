# Adding the screen lock

The zip holds every new and changed file since pull request 11.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-lock &&
cd void-os-lock &&
git switch -c screen-lock &&
unzip -oq ../void-os-lock.zip &&
git add -A &&
git update-index --chmod=+x tools/lock-test.py &&
git commit -qm "PIN screen lock" &&
git -c http.version=HTTP/1.1 push -u origin screen-lock
```

Then open a pull request from `screen-lock` into `nebula-kernel-0.2.0`.
