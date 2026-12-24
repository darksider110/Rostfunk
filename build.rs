use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_in_dir(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join("rc.exe");
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

fn find_rc_in_sdk_bin(bin: &Path) -> Option<PathBuf> {
    let mut versions: Vec<PathBuf> = fs::read_dir(bin)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    versions.reverse();

    for version_dir in versions {
        if let Some(rc) = find_rc_in_dir(&version_dir.join("x64")) {
            return Some(rc);
        }
        if let Some(rc) = find_rc_in_dir(&version_dir) {
            return Some(rc);
        }
    }
    None
}

fn find_rc() -> Option<PathBuf> {
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            if let Some(rc) = find_rc_in_dir(&dir) {
                return Some(rc);
            }
        }
    }

    let mut sdk_roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = env::var_os("WindowsSdkDir") {
        sdk_roots.push(PathBuf::from(dir));
    }
    if let Some(dir) = env::var_os("ProgramFiles(x86)") {
        sdk_roots.push(PathBuf::from(dir).join("Windows Kits").join("10"));
    }
    if let Some(dir) = env::var_os("ProgramFiles") {
        sdk_roots.push(PathBuf::from(dir).join("Windows Kits").join("10"));
    }

    for root in sdk_roots {
        let bin = if root.join("bin").is_dir() {
            root.join("bin")
        } else if root.join("Windows Kits").join("10").join("bin").is_dir() {
            root.join("Windows Kits").join("10").join("bin")
        } else {
            continue;
        };
        if let Some(rc) = find_rc_in_sdk_bin(&bin) {
            return Some(rc);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=assets/rostfunk.ico");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    let icon_path = manifest_dir.join("assets").join("rostfunk.ico");
    if !icon_path.is_file() {
        panic!("icon file not found: {}", icon_path.display());
    }

    let rc_path = out_dir.join("rostfunk.rc");
    let res_path = out_dir.join("rostfunk.res");
    let icon_for_rc = icon_path.to_string_lossy().replace('\\', "/");
    let rc_contents = format!("1 ICON \"{icon_for_rc}\"\n");
    fs::write(&rc_path, rc_contents).expect("failed to write resource script");

    let rc_exe = find_rc().expect("rc.exe not found in PATH or Windows Kits bin directory");
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .output()
        .unwrap_or_else(|error| panic!("failed to run {}: {error}", rc_exe.display()));
    if !output.status.success() {
        panic!(
            "rc.exe failed with {}: {}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let res_metadata = fs::metadata(&res_path)
        .unwrap_or_else(|error| panic!("failed to stat {}: {error}", res_path.display()));
    if !res_metadata.is_file() || res_metadata.len() == 0 {
        panic!("generated resource file is missing or empty: {}", res_path.display());
    }

    println!("cargo:rustc-link-arg-bins={}", res_path.display());

    println!("cargo:rerun-if-changed=ui/theme.slint");
    println!("cargo:rerun-if-changed=ui/settings.slint");
    slint_build::compile("ui/settings.slint").unwrap();
}
