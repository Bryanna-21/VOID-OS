# Adding time, settings and the roadmap checklist

The zip holds every new and changed file since `nebula-kernel-0.2.0` at pull request #7,
including the earlier frozen-app, keyboard and scrolling change. It is safe to apply
whether or not that one has been merged.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-phase1 &&
cd void-os-phase1 &&
git switch -c phase1 &&
unzip -oq ../void-os-phase1.zip &&
git add -A &&
git update-index --chmod=+x tools/soak-test.py scripts/sbom.py &&
git commit -qm "Real date and time, settings, clock and calendar, roadmap checklist" &&
git -c http.version=HTTP/1.1 push -u origin phase1
```

Then open a pull request from `phase1` into `nebula-kernel-0.2.0`.
