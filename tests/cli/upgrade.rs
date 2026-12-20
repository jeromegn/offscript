use super::{Directory, success};
use std::{fs, process::Command};

#[test]
fn version_identifies_the_executable_and_target() {
    let dir = Directory::new();
    let version = success(dir.call(&["--version"]));
    assert!(version.starts_with(concat!("offscript ", env!("CARGO_PKG_VERSION"), " (")));
    assert!(version.contains(env!("OFFSCRIPT_HOST_TRIPLE")), "{version}");
    let id = option_env!("OFFSCRIPT_BUILD_REVISION")
        .filter(|s| !s.is_empty())
        .unwrap_or(env!("OFFSCRIPT_RUNTIME_BUILD_ID"));
    assert!(version.contains(id), "{version}");
    assert_eq!(version, success(dir.call(&["-V"])));
}

#[test]
fn upgrade_options_and_offline_mode() {
    let dir = Directory::new();
    let help = success(dir.call(&["help", "upgrade"]));
    assert_eq!(help, success(dir.call(&["upgrade", "--help"])));
    assert!(help.contains("--version") && help.contains("--from"));
    for args in [
        &["upgrade", "--from"][..],
        &["upgrade", "--version"],
        &["upgrade", "--version", "v0.1.0", "--from", "archive"],
        &["upgrade", "--wrong"],
        &["upgrade"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_OFFLINE", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(!result.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        if args.len() == 1 {
            assert!(stderr.contains("OFFSCRIPT_OFFLINE"), "{stderr}");
        } else {
            assert!(!stderr.contains("offscript-install:"), "{stderr}");
        }
    }
}

#[cfg(unix)]
#[test]
fn offline_upgrade_replaces_only_the_resolved_installation() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::symlink;
    let dir = Directory::new();
    let bin = dir.0.join("my bin");
    let exe = bin.join("offscript");
    fs::create_dir(&bin).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_offscript"), &exe).unwrap();
    symlink(&exe, dir.0.join("alias")).unwrap();
    // A GNU-hosted CLI must be able to switch to the static Linux release.
    let target = env!("OFFSCRIPT_HOST_TRIPLE").replace("-linux-gnu", "-linux-musl");
    let name = format!("offscript-v1.2.3-{target}");
    let archive = format!("{name}.tar.gz");
    let nested = dir.0.join("local $(echo ignored)");
    fs::create_dir_all(nested.join(&name)).unwrap();
    let replacement = format!("#!/bin/sh\necho 'offscript 1.2.3 (revision test; {target}; fixture)'\n");
    fs::write(nested.join(&name).join("offscript"), &replacement).unwrap();
    success(
        Command::new("tar")
            .current_dir(&nested)
            .args(["-czf", &archive, &name])
            .output()
            .unwrap(),
    );
    let checksum = nested.join(format!("{archive}.sha256"));
    let launch = || {
        Command::new(dir.0.join("alias"))
            .current_dir(&dir.0)
            .env("OFFSCRIPT_OFFLINE", "1")
            .env("OFFSCRIPT_INSTALL_DIR", dir.0.join("other"))
            .args(["upgrade", "--from"])
            .arg(nested.join(&archive))
            .output()
            .unwrap()
    };
    fs::write(&checksum, format!("{}  {archive}\n", "0".repeat(64))).unwrap();
    let failed = launch();
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("checksum mismatch"));
    let digest = Sha256::digest(fs::read(nested.join(&archive)).unwrap());
    fs::write(&checksum, format!("{digest:x}  {archive}\n")).unwrap();
    success(launch());
    assert!(dir.0.join("alias").is_symlink());
    assert_eq!(fs::read(&exe).unwrap(), replacement.as_bytes());
    assert!(!dir.0.join("other").exists());
}
