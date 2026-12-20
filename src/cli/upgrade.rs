//! Self-update an archive installation using the same installer as a fresh
//! install. Keep the script inside the CLI so an update only downloads the
//! versioned archive and its checksum.
use anyhow::{Context, Result, bail, ensure};
use std::{env, ffi::OsStr, process::Command};

const INSTALLER: &str = include_str!("../../scripts/install.sh");
const USAGE: &str = "offscript upgrade [--version TAG | --from ARCHIVE.tar.gz]";

pub(super) fn help() -> Result<()> {
    println!(
        "{USAGE}

Update this Offscript executable to the latest stable release from GitHub.
Linux downloads use static musl builds on both glibc and musl systems.
For a package manager installation, use the same manager to upgrade.

  --version TAG   Install a specific release (for example, v0.1.0).
  --from ARCHIVE  Use a local archive and its adjacent .sha256 file offline.

The installer checks the download and runs the new binary before replacing
the existing one. OFFSCRIPT_VERSION pins the default release."
    );
    Ok(())
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    // Only the embedded source is shell code. User input is always passed
    // separately in the argument vector or environment.
    let mut install = Command::new("/bin/sh");
    install.args(["-c", INSTALLER, "offscript-install"]);
    match args.next().as_deref() {
        Some("--help" | "-h") => return help(),
        Some("--version") => {
            let tag = args
                .next()
                .filter(|s| !s.is_empty())
                .context("--version requires a release tag")?;
            install.env("OFFSCRIPT_VERSION", tag);
        }
        Some("--from") => {
            let path = args
                .next()
                .filter(|s| !s.is_empty())
                .context("--from requires an archive path")?;
            install.args(["--from", &path]);
        }
        Some(other) => bail!("unexpected argument {other}\nUsage: {USAGE}"),
        None => (),
    }
    ensure!(args.next().is_none(), "Usage: {USAGE}");

    // A symlink on PATH should keep pointing at the updated installation.
    // Never create a second executable beside a renamed or managed binary.
    let path = env::current_exe()
        .context("locating this Offscript executable")?
        .canonicalize()
        .context("resolving this Offscript executable")?;
    ensure!(
        path.file_name() == Some(OsStr::new("offscript")),
        "cannot upgrade {} in place. Use your original installation method",
        path.display()
    );
    let dir = path
        .parent()
        .context("locating the installation directory")?;
    let status = install
        .env("OFFSCRIPT_INSTALL_DIR", dir)
        .status()
        .context("starting the Offscript installer with /bin/sh")?;
    ensure!(status.success(), "upgrade failed for {}", path.display());
    Ok(())
}
