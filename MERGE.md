# Moving to the `kernel/` and `userspace/` layout

The zip holds only new and changed files, with paths from the repository root. Unzipping
cannot delete or move anything, so the old directories are removed first. Start from a
clean working tree.

```sh
git switch nebula-kernel-0.2.0
git pull origin nebula-kernel-0.2.0
git switch -c layout
git rm -rq src user tests build.rs linker-a32.ld linker-a64.ld
unzip -o /c/Users/bryan/Downloads/void-os-layout.zip
git add -A
git update-index --chmod=+x tools/qemu-run.sh tools/shell-test.py
git commit -m "Split into kernel/ and userspace/; add init and recovery shell"
git push -u origin layout
```
