# Adding services, the process monitor, power control and setting the time

The zip holds every new and changed file since `nebula-kernel-0.2.0` at pull request #9.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-system &&
cd void-os-system &&
git switch -c system &&
unzip -oq ../void-os-system.zip &&
git add -A &&
git commit -qm "Services and system log, process monitor, restart and power off, set date and time" &&
git -c http.version=HTTP/1.1 push -u origin system
```

Then open a pull request from `system` into `nebula-kernel-0.2.0`.
