# Adding signed boot and clearer CI

The zip holds only new and changed files, with paths from the repository root. On your
`bootloader` branch:

```sh
git switch bootloader
unzip -o /c/Users/bryan/Downloads/void-os-update-2.zip
git add -A
git update-index --chmod=+x scripts/ci-run.sh
git commit -m "Signed boot images, slow-runner fixes, CI error annotations"
git push
```
