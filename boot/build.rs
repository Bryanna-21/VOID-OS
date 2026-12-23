fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let ld = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        _ if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("none") => return,
        Ok("aarch64") => "link-a64.ld",
        Ok("arm") => "link-a32.ld",
        _ => panic!("nebula-boot supports aarch64 and armv7a only"),
    };
    println!("cargo:rerun-if-changed={ld}");
    println!("cargo:rustc-link-arg-bins=-T{dir}/{ld}");
    println!("cargo:rustc-link-arg-bins=--build-id=none");
}
