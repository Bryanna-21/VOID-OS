fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=../link.ld.in");
    let base: u64 = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => 0x40_0000_0000,
        Ok("arm") => 0xd000_0000,
        _ => return,
    };
    let script = std::fs::read_to_string(format!("{dir}/../link.ld.in"))
        .unwrap()
        .replace("@BASE@", &format!("{base:#x}"));
    let out = format!("{}/link.ld", std::env::var("OUT_DIR").unwrap());
    std::fs::write(&out, script).unwrap();
    println!("cargo:rustc-link-arg-bins=-T{out}");
    println!("cargo:rustc-link-arg-bins=--build-id=none");
    // Pages are 4 KiB; the default of 64 KiB pads every embedded program with zeros.
    println!("cargo:rustc-link-arg-bins=-zmax-page-size=4096");
}
