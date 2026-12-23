# Adding the bootloader and workflows

The zip holds only new and changed files, with paths from the repository root. From the
folder of your clone:

```sh
git switch -c bootloader
unzip -o /c/Users/bryan/Downloads/void-os-bootloader-workflows.zip
git add -A
git update-index --chmod=+x scripts/check.sh scripts/setup-ci.sh tools/boot-test.sh tools/mkboot.py
git commit -m "Add Nebula Boot and CI workflows"
git push -u origin bootloader
```
