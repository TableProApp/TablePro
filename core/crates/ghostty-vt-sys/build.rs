// Never touches the network: scripts/ghostty-vt/fetch.sh downloads what this checks against ghostty-vt.lock.

use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

const LOCK: &str = "ghostty-vt.lock";
const FETCH: &str = "scripts/ghostty-vt/fetch.sh (fetch.ps1 on Windows)";
const ZIG_SERIES: &str = "0.17.";
// The engine keeps no snapshots, draws no custom glyphs and shows no images; without kitty-graphics no image is stored.
const VT_FEATURES: &str = "-snapshot,-glyph-protocol,-kitty-graphics";

type BuildResult<T> = Result<T, Box<dyn Error>>;

struct BuildError(String);

// main's error prints through Debug, so it shows the message alone.
impl fmt::Debug for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for BuildError {}

fn fail<T>(message: String) -> BuildResult<T> {
    Err(Box::new(BuildError(message)))
}

fn main() -> BuildResult<()> {
    println!("cargo::rerun-if-changed={LOCK}");
    for name in ["GHOSTTY_VT_LIB_DIR", "GHOSTTY_VT_SOURCES", "ZIG"] {
        println!("cargo::rerun-if-env-changed={name}");
    }

    let target = env::var("TARGET")?;
    let Some(zig_target) = zig_target(&target) else {
        return fail(format!(
            "libghostty-vt is not built for {target}: the terminal runs on macOS, Linux (gnu) and Windows (MSVC), \
             on x86_64 and aarch64"
        ));
    };
    let windows = target.ends_with("-windows-msvc");

    let (prefix, lib_dir) = match non_empty_env("GHOSTTY_VT_LIB_DIR") {
        Some(dir) => {
            let prefix = PathBuf::from(dir);
            let lib_dir = lib_dir(&prefix, windows)?;
            println!(
                "cargo::rerun-if-changed={}",
                lib_dir.join(static_lib_name(windows)).display()
            );
            (prefix, lib_dir)
        }
        None => {
            let prefix = build(&target, &zig_target)?;
            let lib_dir = lib_dir(&prefix, windows)?;
            (prefix, lib_dir)
        }
    };

    println!(
        "cargo::rustc-link-search=native={}",
        static_only(&lib_dir, windows)?.display()
    );
    if windows {
        println!("cargo::rustc-link-lib=static=ghostty-vt-static");
        // The Zig standard library inside the static lib calls NT functions directly.
        println!("cargo::rustc-link-lib=dylib=ntdll");
    } else {
        println!("cargo::rustc-link-lib=static=ghostty-vt");
    }
    if target.ends_with("-linux-gnu") {
        // exp and log live in glibc's libm; on macOS they are in libSystem, which every program links.
        println!("cargo::rustc-link-lib=dylib=m");
    }
    println!("cargo::metadata=include={}", prefix.join("include").display());
    Ok(())
}

fn zig_target(target: &str) -> Option<String> {
    let (arch, rest) = target.split_once('-')?;
    if arch != "x86_64" && arch != "aarch64" {
        return None;
    }
    let os = match rest {
        // The macOS app's floor in apple/project.yml; apple/scripts/lib/deployment-target.sh fails a member above it.
        "apple-darwin" => "macos.13.0",
        // The glibc of Ubuntu 26.04 and Fedora 44, the oldest releases the Linux packages ship to.
        "unknown-linux-gnu" => "linux-gnu.2.43",
        "pc-windows-msvc" => "windows-msvc",
        _ => return None,
    };
    Some(format!("{arch}-{os}"))
}

fn static_lib_name(windows: bool) -> &'static str {
    if windows {
        "ghostty-vt-static.lib"
    } else {
        "libghostty-vt.a"
    }
}

fn lib_dir(prefix: &Path, windows: bool) -> BuildResult<PathBuf> {
    let name = static_lib_name(windows);
    for dir in [prefix.join("lib"), prefix.to_path_buf()] {
        if dir.join(name).is_file() {
            return Ok(dir);
        }
    }
    fail(format!("{} holds no lib/{name} or {name}", prefix.display()))
}

// The macOS linker takes a dylib over an archive of the same name in one folder, and the build installs both.
fn static_only(lib_dir: &Path, windows: bool) -> BuildResult<PathBuf> {
    let name = static_lib_name(windows);
    let dir = PathBuf::from(env::var("OUT_DIR")?).join("link");
    fs::create_dir_all(&dir)?;
    fs::copy(lib_dir.join(name), dir.join(name))?;
    Ok(dir)
}

fn non_empty_env(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

struct Record {
    name: String,
    file: String,
    sha256: String,
}

fn read_lock(path: &Path) -> BuildResult<Vec<Record>> {
    let text = fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let mut records = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [name, file, sha256, _url] = fields[..] else {
            return fail(format!("{} has a malformed line: {line}", path.display()));
        };
        records.push(Record {
            name: name.to_owned(),
            file: file.to_owned(),
            sha256: sha256.to_ascii_lowercase(),
        });
    }
    Ok(records)
}

fn record<'a>(records: &'a [Record], name: &str) -> BuildResult<&'a Record> {
    match records.iter().find(|record| record.name == name) {
        Some(record) => Ok(record),
        None => fail(format!("{LOCK} has no {name} record")),
    }
}

fn build(target: &str, zig_target: &str) -> BuildResult<PathBuf> {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let records = read_lock(&manifest_dir.join(LOCK))?;
    let source = record(&records, "ghostty-vt-source")?;
    let deps = record(&records, "ghostty-vt-deps")?;
    let sources = non_empty_env("GHOSTTY_VT_SOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../.cache/ghostty-vt"));

    let zig = find_zig(&records, &sources)?;
    let version = zig_version(&zig)?;

    let out = PathBuf::from(env::var("OUT_DIR")?);
    let src = out.join("src");
    let prefix = out.join("prefix");
    let source_dir = src.join(archive_stem(&source.file)?);
    let deps_dir = src.join(archive_stem(&deps.file)?);

    let mut args: Vec<OsString> = vec!["build".into(), "--prefix".into(), prefix.clone().into_os_string()];
    args.extend(["--system".into(), deps_dir.clone().into_os_string()]);
    args.extend(["--cache-dir".into(), out.join("zig-cache").into_os_string()]);
    args.extend(
        [
            "-Doptimize=ReleaseFast".to_owned(),
            "-Dcpu=baseline".to_owned(),
            format!("-Dtarget={zig_target}"),
            format!("-Dvt-features={VT_FEATURES}"),
        ]
        .map(OsString::from),
    );

    let stamp = out.join("stamp");
    let expected = format!("{} {} zig {version} {args:?}\n", source.sha256, deps.sha256);
    if fs::read_to_string(&stamp).is_ok_and(|found| found == expected)
        && prefix
            .join("lib")
            .join(static_lib_name(target.ends_with("-windows-msvc")))
            .is_file()
    {
        return Ok(prefix);
    }

    remove_dir(&src)?;
    remove_dir(&prefix)?;
    fs::create_dir_all(&src)?;
    unpack(&verified(&sources, source)?, &src)?;
    unpack(&verified(&sources, deps)?, &src)?;

    let mut zig_build = zig_command(&zig);
    zig_build
        .args(&args)
        .current_dir(&source_dir)
        // A fresh global cache of the build's own, as PACKAGING-LIBGHOSTTY.md requires next to --system.
        .env("ZIG_GLOBAL_CACHE_DIR", out.join("zig-global-cache"))
        // Zig installs under DESTDIR when it is set, as a packaging step's environment may have it.
        .env_remove("DESTDIR")
        // Lines on the build script's stdout are read as cargo directives.
        .stdout(Stdio::from(io::stderr()));
    if let Ok(jobs) = env::var("NUM_JOBS") {
        zig_build.arg(format!("-j{jobs}"));
    }
    for (name, value) in msvc_environment(target)? {
        zig_build.env(name, value);
    }
    let status = zig_build
        .status()
        .map_err(|error| format!("cannot run {}: {error}", zig.display()))?;
    if !status.success() {
        return fail(format!(
            "zig build for {zig_target} failed with {status}; its output is above"
        ));
    }

    // About 270 MB that only a rebuild from scratch would read, and a stamp change always starts one.
    for dir in [&src, &out.join("zig-cache"), &out.join("zig-global-cache")] {
        remove_dir(dir)?;
    }
    fs::write(&stamp, expected)?;
    Ok(prefix)
}

fn archive_stem(file: &str) -> BuildResult<&str> {
    match file.strip_suffix(".tar.gz") {
        Some(stem) => Ok(stem),
        None => fail(format!("{LOCK} names {file}, which is not a .tar.gz")),
    }
}

fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

// The archive is hashed and unpacked from the same bytes, so nothing can swap the file between the two.
fn verified(dir: &Path, record: &Record) -> BuildResult<Vec<u8>> {
    let path = dir.join(&record.file);
    let bytes = fs::read(&path).map_err(|error| {
        format!(
            "cannot read {}: {error}. Run {FETCH}, or set GHOSTTY_VT_SOURCES to the folder holding it",
            path.display()
        )
    })?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != record.sha256 {
        return fail(format!(
            "{} has sha256 {actual}, but {LOCK} pins {}",
            path.display(),
            record.sha256
        ));
    }
    Ok(bytes)
}

fn unpack(bytes: &[u8], into: &Path) -> BuildResult<()> {
    tar::Archive::new(flate2::read::GzDecoder::new(bytes)).unpack(into)?;
    Ok(())
}

fn find_zig(records: &[Record], sources: &Path) -> BuildResult<PathBuf> {
    if let Some(zig) = non_empty_env("ZIG") {
        let zig = PathBuf::from(zig);
        if zig.is_absolute() {
            return Ok(zig);
        }
        return on_path(&zig.to_string_lossy());
    }
    if let Some(fetched) = fetched_zig(records, sources) {
        return Ok(fetched);
    }
    on_path("zig")
}

fn fetched_zig(records: &[Record], sources: &Path) -> Option<PathBuf> {
    let host = env::var("HOST").ok()?;
    let (arch, rest) = host.split_once('-')?;
    let os = match rest {
        "apple-darwin" => "macos",
        "unknown-linux-gnu" => "linux",
        "pc-windows-msvc" => "windows",
        _ => return None,
    };
    let archive = &records
        .iter()
        .find(|record| record.name == format!("zig-{arch}-{os}"))?
        .file;
    let dir = archive
        .strip_suffix(".tar.xz")
        .or_else(|| archive.strip_suffix(".zip"))?;
    let zig = sources.join(dir).join(exe("zig"));
    zig.is_file().then_some(zig)
}

fn on_path(name: &str) -> BuildResult<PathBuf> {
    println!("cargo::rerun-if-env-changed=PATH");
    let file = exe(name);
    let found = env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(&file))
            .find(|candidate| candidate.is_file())
    });
    match found {
        Some(zig) => Ok(zig),
        None => fail(format!(
            "found no {file} on PATH. Run {FETCH}, set ZIG to a Zig {ZIG_SERIES}x, or set GHOSTTY_VT_LIB_DIR \
             to a libghostty-vt already built"
        )),
    }
}

fn exe(name: &str) -> String {
    if cfg!(windows) && !name.ends_with(".exe") {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

fn zig_version(zig: &Path) -> BuildResult<String> {
    let output = zig_command(zig)
        .arg("version")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run {}: {error}", zig.display()))?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || !version.starts_with(ZIG_SERIES) {
        return fail(format!(
            "{} is Zig {version:?}, and libghostty-vt 1.1.0 builds only with Zig {ZIG_SERIES}x. Run {FETCH}, \
             which unpacks the Zig build.rs looks for, or set ZIG to a Zig {ZIG_SERIES}x",
            zig.display()
        ));
    }
    Ok(version)
}

#[expect(
    clippy::disallowed_methods,
    reason = "the build runs Zig in cargo's environment; tablepro_process would hand it the login shell's PATH"
)]
fn zig_command(zig: &Path) -> Command {
    Command::new(zig)
}

// Zig finds MSVC and the Windows SDK through a developer prompt's environment, which cc rebuilds from the registry.
#[cfg(windows)]
fn msvc_environment(target: &str) -> BuildResult<Vec<(OsString, OsString)>> {
    if !target.ends_with("-windows-msvc") {
        return Ok(Vec::new());
    }
    match cc::windows_registry::find_tool(target, "link.exe") {
        Some(tool) => Ok(tool.env().to_vec()),
        None => fail(format!(
            "found no MSVC link.exe for {target}. Install the Visual Studio C++ build tools and a Windows SDK"
        )),
    }
}

#[cfg(not(windows))]
fn msvc_environment(target: &str) -> BuildResult<Vec<(OsString, OsString)>> {
    if target.ends_with("-windows-msvc") {
        return fail(format!(
            "libghostty-vt for {target} builds only on Windows, where Zig finds MSVC and the Windows SDK. Build it \
             there, or set GHOSTTY_VT_LIB_DIR to a build of it"
        ));
    }
    Ok(Vec::new())
}
