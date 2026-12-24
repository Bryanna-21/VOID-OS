# Adding the screen, touch and home screen

The zip holds only new and changed files, with paths from the repository root.

```sh
git switch nebula-kernel-0.2.0
git pull origin nebula-kernel-0.2.0
git switch -c display
unzip -o /c/Users/bryan/Downloads/void-os-display.zip
git add -A
git update-index --chmod=+x tools/ui-test.py
git commit -m "Add screen, touch and a home screen"
git push -u origin display
```
