# Adding networking and apps

The zip holds every new and changed file since pull request 10.

```sh
cd /c/Users/bryan/Downloads &&
git clone -c core.autocrlf=false -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-network &&
cd void-os-network &&
git switch -c network &&
unzip -oq ../void-os-network.zip &&
git add -A &&
git update-index --chmod=+x tools/net-test.py &&
git commit -qm "Networking, BridgeLine, EXILE Store, Guardian and launcher search" &&
git -c http.version=HTTP/1.1 push -u origin network
```

Then open a pull request from `network` into `nebula-kernel-0.2.0`.
