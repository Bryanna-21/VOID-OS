# Adding phone apps, shipping and the first Android tools

The zip holds every new and changed file since pull request 12.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-phone &&
cd void-os-phone &&
git switch -c phone-shipping &&
unzip -oq ../void-os-phone.zip &&
git add -A &&
git update-index --chmod=+x tools/phone-test.py tools/update-test.py tools/android-image.py tools/phone-info.sh &&
git commit -qm "Phone apps, system packages, first-boot setup, factory reset, updates" &&
git -c http.version=HTTP/1.1 push -u origin phone-shipping
```

Then open a pull request from `phone-shipping` into `nebula-kernel-0.2.0`.
