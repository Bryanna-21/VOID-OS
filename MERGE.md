# Fixing the bootloader tests on GitHub

On your `bootloader` branch:

```sh
git switch bootloader
unzip -o /c/Users/bryan/Downloads/void-os-ci-fix.zip
git add -A
git commit -m "Fix mkboot.py arguments on Python before 3.13"
git push
```
