# Adding separate apps, the keyboard and Notes

The zip holds only new and changed files, with paths from the repository root.

```sh
git switch nebula-kernel-0.2.0
git pull origin nebula-kernel-0.2.0
git switch -c userland
unzip -o /c/Users/bryan/Downloads/void-os-userland.zip
git add -A
git commit -m "Separate apps, on-screen keyboard and Notes"
git push -u origin userland
```
