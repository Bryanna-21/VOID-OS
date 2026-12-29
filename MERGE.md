# Adding file management and several notes

The zip holds every new and changed file since `nebula-kernel-0.2.0` at pull request #8.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-files &&
cd void-os-files &&
git switch -c files &&
unzip -oq ../void-os-files.zip &&
git add -A &&
git commit -qm "File manager, rename, move and copy, folders, three notes, protect system files" &&
git -c http.version=HTTP/1.1 push -u origin files
```

Then open a pull request from `files` into `nebula-kernel-0.2.0`.
