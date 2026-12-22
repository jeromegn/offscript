//! One location for regenerable artifacts. Persistent VM volumes have a separate state directory.
use std::ffi::OsString;
use std::path::PathBuf;

pub(crate) fn root() -> Option<PathBuf> {
    resolve(|name| std::env::var_os(name), cfg!(target_os = "macos"))
}

fn resolve(mut var: impl FnMut(&str) -> Option<OsString>, macos: bool) -> Option<PathBuf> {
    // Never silently redirect an explicit private cache into a shared default.
    if let Some(directory) = var("OFFSCRIPT_CACHE_DIR") {
        let path = PathBuf::from(directory);
        return path.is_absolute().then_some(path);
    }
    if let Some(mut path) = var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        path.push("offscript");
        return Some(path);
    }
    let mut home = PathBuf::from(var("HOME")?);
    if !home.is_absolute() {
        return None;
    }
    home.push(if macos {
        "Library/Caches/offscript"
    } else {
        ".cache/offscript"
    });
    Some(home)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn path(
        override_dir: Option<&str>,
        xdg: Option<&str>,
        home: Option<&str>,
        macos: bool,
    ) -> Option<PathBuf> {
        resolve(
            |name| {
                match name {
                    "OFFSCRIPT_CACHE_DIR" => override_dir,
                    "XDG_CACHE_HOME" => xdg,
                    "HOME" => home,
                    _ => unreachable!(),
                }
                .map(OsString::from)
            },
            macos,
        )
    }

    #[test]
    fn platform_defaults_and_precedence() {
        for (mac, default) in [
            (false, "/user/.cache/offscript"),
            (true, "/user/Library/Caches/offscript"),
        ] {
            for xdg in [None, Some(""), Some("relative")] {
                assert_eq!(path(None, xdg, Some("/user"), mac), Some(default.into()));
            }
            assert_eq!(
                path(None, Some("/xdg"), None, mac),
                Some("/xdg/offscript".into())
            );
            assert_eq!(
                path(Some("/own"), Some("/xdg"), Some("/user"), mac),
                Some("/own".into())
            );
        }
    }

    #[test]
    fn invalid_locations_never_select_the_working_directory() {
        for mac in [false, true] {
            for bad in ["", "relative"] {
                assert_eq!(path(Some(bad), Some("/xdg"), Some("/user"), mac), None);
                assert_eq!(path(None, None, Some(bad), mac), None);
            }
            assert_eq!(path(None, None, None, mac), None);
        }
    }
}
