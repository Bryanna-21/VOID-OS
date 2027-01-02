//! `cargo xtask <command>`, from the repository root. One place that knows how the system
//! is built, checked, run and packaged; `build.sh`, `run.sh` and `scripts/check.sh` call it.
// The disk format and its checks, shared with the loader and kernel, which name each
// other from the crate root.
#[allow(dead_code)]
#[path = "../../../kernel/src/bootfmt.rs"]
mod bootfmt;
#[allow(dead_code)]
#[path = "../../../kernel/src/ed25519.rs"]
mod ed25519;
mod image;
mod package;
#[allow(dead_code)]
#[path = "../../../kernel/src/package.rs"]
mod package_format;
#[path = "../../../kernel/src/sha256.rs"]
mod sha256;
#[allow(dead_code)]
#[path = "../../../kernel/src/sha512.rs"]
mod sha512;

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: cargo xtask <command>
  build [aarch64|armv7|all]          kernel, programs and bootloader into dist/
  check                              format, lint, host tests, no outside crates
  qemu ARCH [shell|gui] [QEMU ARGS]  boot in QEMU; without a mode, run the self-test
  mkimg ARCH [--out FILE] [--key PEM]   boot disk with the built kernel in slot A
  package-zip [--out FILE] [--key PEM]  kernels, bootloaders and boot disks in one zip
  pack ARCH ELF OUT NAME LABEL VERSION [data] [files] [net] [system] [--key PEM]  make an app package
  appkey PEM                         the value of VOID_PACKAGE_KEY for a signing key
Environment for build: VOID_PACKAGE_KEY=hex makes the kernel install only signed packages;
VOID_SIGNING_KEY=PEM signs the sample package.
Environment for qemu: CPUS=4 MEM=1G DISK=path. ARCH is aarch64 or armv7.";

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    Aarch64,
    Armv7,
}

impl Arch {
    pub const ALL: [Arch; 2] = [Arch::Aarch64, Arch::Armv7];

    pub fn parse(s: &str) -> Result<Arch> {
        match s {
            "aarch64" => Ok(Arch::Aarch64),
            "armv7" => Ok(Arch::Armv7),
            _ => Err(format!("unknown processor {s:?}: aarch64 or armv7")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Arch::Aarch64 => "aarch64",
            Arch::Armv7 => "armv7",
        }
    }
    pub fn target(self) -> &'static str {
        match self {
            Arch::Aarch64 => "aarch64-unknown-none-softfloat",
            Arch::Armv7 => "armv7a-none-eabi",
        }
    }
    pub fn kernel(self) -> &'static str {
        match self {
            Arch::Aarch64 => "Image",
            Arch::Armv7 => "zImage",
        }
    }
    fn qemu(self) -> (&'static str, &'static str) {
        match self {
            Arch::Aarch64 => ("qemu-system-aarch64", "cortex-a53"),
            Arch::Armv7 => ("qemu-system-arm", "cortex-a7"),
        }
    }
}

/// The repository root.
pub fn root() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.ancestors()
        .nth(2)
        .expect("tools/xtask is two deep")
        .into()
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write(path: &Path, data: &[u8]) -> Result<()> {
    std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}

/// A file the build makes, with a hint if it is not there.
pub fn built(arch: Arch, name: &str) -> Result<Vec<u8>> {
    let path = root().join("dist").join(arch.name()).join(name);
    read(&path).map_err(|e| format!("{e} (run: cargo xtask build {})", arch.name()))
}

fn run(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .map_err(|e| format!("cannot run {:?}: {e}", command.get_program()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?} failed: {status}"))
    }
}

fn output(command: &mut Command) -> Result<String> {
    let out = command
        .output()
        .map_err(|e| format!("cannot run {:?}: {e}", command.get_program()))?;
    if !out.status.success() {
        return Err(format!("{command:?} failed: {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Cargo in the repository root. The standard library for the bare-metal targets is built
/// from source, which needs `RUSTC_BOOTSTRAP` on a stable compiler.
fn cargo(args: &[&str]) -> Command {
    let mut c = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    c.args(args).current_dir(root()).env("RUSTC_BOOTSTRAP", "1");
    c
}

fn bare(command: &mut Command, arch: Arch, std: &str) {
    command.args([
        "--target",
        arch.target(),
        &format!("-Zbuild-std={std}"),
        "-Zbuild-std-features=compiler-builtins-mem",
    ]);
}

// ---- build ------------------------------------------------------------------------

/// Programs the kernel installs as they are: `init`, the recovery shell and the tests.
const PROGRAMS: [&str; 4] = ["init", "shell", "selftest", "probe"];

/// The launcher and the system's apps, each shipped as a package: name and label.
const APPS: [(&str, &str); 15] = [
    ("launcher", "EXILE"),
    ("about", "ABOUT"),
    ("files", "FILES"),
    ("calc", "CALC"),
    ("paint", "PAINT"),
    ("notes", "NOTES"),
    ("clock", "CLOCK"),
    ("settings", "SETTINGS"),
    ("system", "SYSTEM"),
    ("bridgeline", "BRIDGELINE"),
    ("store", "STORE"),
    ("guardian", "GUARDIAN"),
    ("phone", "PHONE"),
    ("messages", "MESSAGES"),
    ("contacts", "CONTACTS"),
];

fn objcopy() -> Result<OsString> {
    if let Some(set) = env::var_os("OBJCOPY").filter(|s| !s.is_empty()) {
        return Ok(set);
    }
    for name in ["llvm-objcopy", "llvm-objcopy-18"] {
        let found = Command::new(name)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if found.is_ok_and(|s| s.success()) {
            return Ok(name.into());
        }
    }
    // rustup's llvm-tools component (see rust-toolchain.toml).
    let sysroot = output(Command::new("rustc").args(["--print", "sysroot"]))?;
    let targets = Path::new(sysroot.trim()).join("lib").join("rustlib");
    let name = format!("llvm-objcopy{}", env::consts::EXE_SUFFIX);
    std::fs::read_dir(&targets)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path().join("bin").join(&name)))
        .find(|path| path.is_file())
        .map(Into::into)
        .ok_or_else(|| "need llvm-objcopy (rustup component add llvm-tools, or set OBJCOPY)".into())
}

fn build(arch: Arch) -> Result<()> {
    let objcopy = objcopy()?;
    let root = root();
    let dist = root.join("dist").join(arch.name());
    std::fs::create_dir_all(dist.join("user")).map_err(|e| e.to_string())?;
    let target = root.join("target");

    // 1. The user programs, which the kernel embeds.
    let mut c = cargo(&[
        "build",
        "--release",
        "--manifest-path",
        "userspace/Cargo.toml",
        "--workspace",
        "--target-dir",
        "target/user",
    ]);
    bare(&mut c, arch, "core,compiler_builtins");
    run(&mut c)?;
    let release = target.join("user").join(arch.target()).join("release");
    for name in PROGRAMS {
        run(Command::new(&objcopy)
            .arg("--strip-all")
            .arg(release.join(name))
            .arg(dist.join("user").join(format!("{name}.elf"))))?;
    }

    let key = env::var_os("VOID_SIGNING_KEY").filter(|k| !k.is_empty());
    for (name, label) in APPS {
        let elf = dist.join("user").join(format!("{name}.elf"));
        run(Command::new(&objcopy)
            .arg("--strip-all")
            .arg(release.join(name))
            .arg(&elf))?;
        let package = pack(
            arch,
            &read(&elf)?,
            &Package {
                name,
                label,
                version: 1,
                permissions: package_format::PERM_SYSTEM,
            },
            key.as_ref().map(Path::new),
        )?;
        write(&dist.join("user").join(format!("{name}.vpk")), &package)?;
    }

    // The sample package: built like an app, but shipped to be installed.
    run(Command::new(&objcopy)
        .arg("--strip-all")
        .arg(release.join("dice"))
        .arg(dist.join("user/dice.elf")))?;
    let sample = pack(
        arch,
        &read(&dist.join("user/dice.elf"))?,
        &Package {
            name: "dice",
            label: "DICE",
            version: 1,
            permissions: package_format::PERM_DATA,
        },
        key.as_ref().map(Path::new),
    )?;
    write(&dist.join("user/dice.vpk"), &sample)?;

    // 2. The kernel.
    let mut c = cargo(&[
        "build",
        "--release",
        "-p",
        "nebula-mobile",
        "--bin",
        "nebula-mobile",
        "--target-dir",
        "target",
    ]);
    bare(&mut c, arch, "core,alloc,compiler_builtins");
    run(&mut c)?;
    let elf = dist.join("nebula-mobile.elf");
    std::fs::copy(
        target.join(arch.target()).join("release/nebula-mobile"),
        &elf,
    )
    .map_err(|e| format!("copying the kernel: {e}"))?;
    run(Command::new(&objcopy)
        .args(["-O", "binary"])
        .arg(&elf)
        .arg(dist.join(arch.kernel())))?;

    // 3. The bootloader.
    let mut c = cargo(&[
        "build",
        "--release",
        "--manifest-path",
        "boot/Cargo.toml",
        "--target-dir",
        "target/boot",
    ]);
    bare(&mut c, arch, "core,compiler_builtins");
    run(&mut c)?;
    run(Command::new(&objcopy)
        .args(["-O", "binary"])
        .arg(
            target
                .join("boot")
                .join(arch.target())
                .join("release/nebula-boot"),
        )
        .arg(dist.join("Boot")))?;
    println!(
        "built dist/{0}/{1} and dist/{0}/Boot",
        arch.name(),
        arch.kernel()
    );
    Ok(())
}

// ---- application packages ----------------------------------------------------------
struct Package<'a> {
    name: &'a str,
    label: &'a str,
    version: u32,
    permissions: u32,
}

/// A colour that stays the same for a name, for the icon.
fn colour(name: &str) -> u32 {
    let hash = sha256::digest(name.as_bytes());
    let part = |b: u8| u32::from(b / 2 + 40);
    part(hash[0]) << 16 | part(hash[1]) << 8 | part(hash[2])
}

fn pack(arch: Arch, program: &[u8], p: &Package, key: Option<&Path>) -> Result<Vec<u8>> {
    let code = match arch {
        Arch::Aarch64 => package_format::ARCH_AARCH64,
        Arch::Armv7 => package_format::ARCH_ARMV7,
    };
    let manifest = package_format::Manifest::new(
        code,
        p.name,
        p.label,
        p.version,
        p.permissions,
        colour(p.name),
        program.len(),
        sha256::digest(program),
    )
    .ok_or("name: a-z 0-9 - (15 at most); label: A-Z 0-9 (11 at most); version from 1")?;
    let mut out = manifest.encode().to_vec();
    if let Some(key) = key {
        let signature = image::sign(key, &out[..package_format::SIGNED])?;
        out[package_format::SIGNED..].copy_from_slice(&signature);
    }
    out.extend_from_slice(program);
    Ok(out)
}

fn pack_command(args: &[String]) -> Result<()> {
    let [arch, elf, out, name, label, version, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let mut permissions = 0;
    let mut key = None;
    let mut rest = rest.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "data" => permissions |= package_format::PERM_DATA,
            "files" => permissions |= package_format::PERM_FILES,
            "net" => permissions |= package_format::PERM_NET,
            "system" => permissions |= package_format::PERM_SYSTEM,
            "--key" => key = Some(PathBuf::from(rest.next().ok_or("--key needs a value")?)),
            _ => return Err(format!("unknown option {a:?}")),
        }
    }
    let package = Package {
        name,
        label,
        version: version.parse().map_err(|_| "the version is a number")?,
        permissions,
    };
    let data = pack(
        Arch::parse(arch)?,
        &read(Path::new(elf))?,
        &package,
        key.as_deref(),
    )?;
    write(Path::new(out), &data)?;
    println!("wrote {out}");
    Ok(())
}

// ---- check ------------------------------------------------------------------------

/// Kernel (root), user programs, bootloader, this tool.
const WORKSPACES: [&str; 4] = [".", "userspace", "boot", "tools/xtask"];

fn check() -> Result<()> {
    println!("== no third-party crates");
    let found = Command::new("git")
        .args(["grep", "-nE", "^source = ", "--", "*Cargo.lock"])
        .current_dir(root())
        .status()
        .map_err(|e| format!("cannot run git: {e}"))?;
    match found.code() {
        Some(1) => {}
        Some(0) => return Err("a dependency comes from outside this repository".into()),
        _ => return Err("git grep failed; is this a git checkout?".into()),
    }

    // The kernel embeds the user programs, so build before linting it.
    for arch in Arch::ALL {
        build(arch)?;
    }
    for w in WORKSPACES {
        println!("== fmt {w}");
        let manifest = format!("{w}/Cargo.toml");
        run(&mut cargo(&[
            "fmt",
            "--all",
            "--check",
            "--manifest-path",
            &manifest,
        ]))?;
    }

    println!("== host tests and lint");
    // .cargo/config.toml makes the bare-metal target the default, so name the host.
    let version = output(Command::new("rustc").arg("-vV"))?;
    let host = version
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .ok_or("rustc did not say what the host is")?;
    let on_host = |command: &str, extra: &[&str], lint: bool| -> Result<()> {
        let mut c = cargo(&[command, "--target", host]);
        c.args(extra);
        if lint {
            c.args(["--", "-D", "warnings"]);
        }
        run(&mut c)
    };
    on_host("test", &["--lib", "--tests"], false)?;
    on_host("clippy", &["--lib", "--tests"], true)?;
    let user = [
        "--manifest-path",
        "userspace/Cargo.toml",
        "--target-dir",
        "target/host-user",
        "-p",
        "libos",
    ];
    on_host("test", &user, false)?;
    on_host("clippy", &[&user[..], &["--lib", "--tests"]].concat(), true)?;
    let boot = [
        "--manifest-path",
        "boot/Cargo.toml",
        "--target-dir",
        "target/host-boot",
        "--lib",
    ];
    on_host("test", &boot, false)?;
    on_host("clippy", &[&boot[..], &["--tests"]].concat(), true)?;
    // This tool may be running from target/xtask, so it is tested somewhere else.
    let tool = [
        "--manifest-path",
        "tools/xtask/Cargo.toml",
        "--target-dir",
        "target/host-xtask",
    ];
    on_host("test", &tool, false)?;
    on_host("clippy", &[&tool[..], &["--all-targets"]].concat(), true)?;

    for arch in Arch::ALL {
        for w in &WORKSPACES[..3] {
            let std = if *w == "." {
                "core,alloc,compiler_builtins"
            } else {
                "core,compiler_builtins"
            };
            println!("== clippy {w} {}", arch.target());
            let manifest = format!("{w}/Cargo.toml");
            let out = format!("target/lint/{}", w.replace('.', "root"));
            let mut c = cargo(&[
                "clippy",
                "--release",
                "--workspace",
                "--bins",
                "--manifest-path",
                &manifest,
                "--target-dir",
                &out,
            ]);
            bare(&mut c, arch, std);
            if *w == "boot" {
                c.arg("--lib");
            }
            c.args(["--", "-D", "warnings"]);
            run(&mut c)?;
        }
    }
    println!("all checks passed");
    Ok(())
}

// ---- qemu -------------------------------------------------------------------------

fn qemu_program(name: &str) -> PathBuf {
    // QEMU for Windows does not add itself to the path.
    if cfg!(windows)
        && let Some(files) = env::var_os("ProgramFiles")
    {
        let installed = Path::new(&files).join("qemu").join(format!("{name}.exe"));
        if installed.is_file() {
            return installed;
        }
    }
    name.into()
}

fn setting(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.into())
}

fn qemu(arch: Arch, mut args: &[String]) -> Result<()> {
    let mode = match args.first().map(String::as_str) {
        Some(mode @ ("shell" | "gui")) => {
            args = &args[1..];
            Some(mode)
        }
        _ => None,
    };
    built(arch, arch.kernel())?;
    let (program, cpu) = arch.qemu();
    let mut c = Command::new(qemu_program(program));
    c.current_dir(root())
        .args(["-machine", "virt,gic-version=2", "-cpu", cpu, "-kernel"])
        .arg(format!("dist/{}/{}", arch.name(), arch.kernel()))
        .args(["-m", &setting("MEM", "1G"), "-smp", &setting("CPUS", "4")])
        .args(["-monitor", "none", "-nic", "none"]);

    let mut disk = setting("DISK", "");
    if disk.is_empty() && mode == Some("gui") {
        disk = "nebula-disk.img".into();
    }
    c.args(["-global", "virtio-mmio.force-legacy=false"]);
    if !disk.is_empty() {
        let path = root().join(&disk);
        if !path.exists() {
            let file = std::fs::File::create(&path).map_err(|e| format!("{disk}: {e}"))?;
            file.set_len(16 << 20).map_err(|e| format!("{disk}: {e}"))?;
        }
        // A comma in the path would be read as the start of another option.
        c.args([
            "-drive",
            &format!("file={},format=raw,if=none,id=d0", disk.replace(',', ",,")),
        ])
        .args(["-device", "virtio-blk-device,drive=d0"]);
    }
    // A network card on QEMU's own private network: 10.0.2.2 is this machine.
    c.args(["-netdev", "user,id=n0"])
        .args(["-device", "virtio-net-device,netdev=n0"]);
    match mode {
        Some("gui") => {
            c.args(["-device", "virtio-gpu-device,xres=480,yres=800"])
                .args(["-device", "virtio-tablet-device", "-serial", "stdio"])
                .args(args);
            run(&mut c)
        }
        Some(_) => {
            c.args(["-display", "none", "-serial", "stdio"]).args(args);
            run(&mut c)
        }
        None => self_test(c, args),
    }
}

fn self_test(mut c: Command, args: &[String]) -> Result<()> {
    let log = env::temp_dir().join(format!("nebula-selftest-{}.log", std::process::id()));
    let mut serial = OsString::from("file:");
    serial.push(&log);
    c.args(["-display", "none", "-append", "selftest", "-serial"])
        .arg(serial)
        .args(args);
    let mut child = c.spawn().map_err(|e| format!("cannot run QEMU: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(status);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let text = std::fs::read(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    let text = String::from_utf8_lossy(&text).replace('\r', "");
    print!("{text}");
    if !status.is_some_and(|s| s.success()) {
        return Err("QEMU failed or timed out".into());
    }
    if !text.contains("NEBULA-MOBILE SELFTEST: PASS") {
        return Err("the self-test did not pass".into());
    }
    Ok(())
}

// ---- command line -------------------------------------------------------------------

/// `--out FILE` and `--key PEM`, in any order.
fn options(args: &[String]) -> Result<(Option<PathBuf>, Option<PathBuf>)> {
    let (mut out, mut key) = (None, None);
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let slot = match a.as_str() {
            "--out" => &mut out,
            "--key" => &mut key,
            _ => return Err(format!("unknown option {a:?}")),
        };
        *slot = Some(args.next().ok_or(format!("{a} needs a value"))?.into());
    }
    Ok((out, key))
}

fn dispatch(args: &[String]) -> Result<()> {
    let (command, rest) = args.split_first().ok_or(USAGE)?;
    match (command.as_str(), rest) {
        ("build", []) => Arch::ALL.into_iter().try_for_each(build),
        ("build", [all]) if all == "all" => Arch::ALL.into_iter().try_for_each(build),
        ("build", [arch]) => build(Arch::parse(arch)?),
        ("check", []) => check(),
        ("qemu", [arch, more @ ..]) => qemu(Arch::parse(arch)?, more),
        ("mkimg", [arch, more @ ..]) => {
            let arch = Arch::parse(arch)?;
            let (out, key) = options(more)?;
            let out = out.unwrap_or_else(|| {
                root()
                    .join("dist")
                    .join(arch.name())
                    .join("nebula-disk.img")
            });
            let disk = image::create(arch, &built(arch, arch.kernel())?, key.as_deref())?;
            image::save(&out, &disk)?;
            println!("wrote {}", out.display());
            Ok(())
        }
        ("package-zip", more) => {
            let (out, key) = options(more)?;
            let out = out.unwrap_or_else(|| root().join("dist").join("nebula.zip"));
            package::write(&out, key.as_deref())?;
            println!("wrote {}", out.display());
            Ok(())
        }
        ("pack", more) => pack_command(more),
        ("appkey", [pem]) => {
            let key = image::public_key(Path::new(pem))?;
            println!("{}", key.map(|b| format!("{b:02x}")).concat());
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
