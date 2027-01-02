use std::{env, fs};
fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=linker-a64.ld");
    println!("cargo:rerun-if-changed=linker-a32.ld");
    println!("cargo:rerun-if-changed=src/arch");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("none") {
        return;
    }
    let (ld, arch) = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => ("linker-a64.ld", "aarch64"),
        Ok("arm") => ("linker-a32.ld", "armv7"),
        _ => panic!("nebula-mobile supports aarch64 and armv7a only"),
    };
    // The bundled user programs are built first (see build.sh).
    let out = env::var("OUT_DIR").unwrap();
    let programs = [
        "init.elf",
        "shell.elf",
        "selftest.elf",
        "probe.elf",
        "launcher.vpk",
        "about.vpk",
        "files.vpk",
        "calc.vpk",
        "paint.vpk",
        "notes.vpk",
        "clock.vpk",
        "settings.vpk",
        "system.vpk",
        "bridgeline.vpk",
        "store.vpk",
        "guardian.vpk",
        "phone.vpk",
        "messages.vpk",
        "contacts.vpk",
    ];
    for name in programs {
        let from = format!("{dir}/../dist/{arch}/user/{name}");
        println!("cargo:rerun-if-changed={from}");
        fs::copy(&from, format!("{out}/{name}"))
            .unwrap_or_else(|e| panic!("{from}: {e}; build with ./build.sh"));
    }
    let sample = format!("{dir}/../dist/{arch}/user/dice.vpk");
    println!("cargo:rerun-if-changed={sample}");
    fs::copy(&sample, format!("{out}/dice.vpk"))
        .unwrap_or_else(|e| panic!("{sample}: {e}; build with ./build.sh"));
    println!("cargo:rustc-link-arg-bins=-T{dir}/{ld}");
    println!("cargo:rustc-link-arg-bins=--gc-sections");
    println!("cargo:rustc-link-arg-bins=--build-id=none");
}
