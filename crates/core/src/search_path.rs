//! Directories searched for command line tools such as `kubectl`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use directories::BaseDirs;

/// `PATH` of an app started from the Dock, used when the variable is missing.
const MACOS_SYSTEM_DIRS: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

/// Directories package managers and installers put tools in: Homebrew, Docker Desktop, MacPorts.
const MACOS_TOOL_DIRS: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"];

/// Per-user tool directories, relative to the home directory.
const MACOS_HOME_TOOL_DIRS: [&str; 5] = [
    ".local/bin",
    ".docker/bin",
    ".krew/bin",
    ".rd/bin",
    "google-cloud-sdk/bin",
];

/// Returns the `PATH` to find command line tools with.
///
/// macOS starts apps from the Dock with the system directories only, so the usual tool directories
/// are added after the inherited ones there. Other systems use `PATH` as it is.
pub fn executable_search_path() -> Option<OsString> {
    let path = std::env::var_os("PATH");
    if !cfg!(target_os = "macos") {
        return path;
    }
    let dirs = BaseDirs::new();
    let home = dirs.as_ref().map(BaseDirs::home_dir);
    Some(with_macos_tool_dirs(path.as_deref(), home))
}

fn with_macos_tool_dirs(path: Option<&OsStr>, home: Option<&Path>) -> OsString {
    // Joining an empty `PATH` would add an empty entry, which means the working directory.
    let mut dirs: Vec<PathBuf> = match path.filter(|path| !path.is_empty()) {
        Some(path) => std::env::split_paths(path).collect(),
        None => MACOS_SYSTEM_DIRS.iter().map(PathBuf::from).collect(),
    };
    let shared = MACOS_TOOL_DIRS.iter().map(PathBuf::from);
    let personal = home
        .into_iter()
        .flat_map(|home| MACOS_HOME_TOOL_DIRS.iter().map(|dir| home.join(dir)));
    for dir in shared.chain(personal) {
        // A directory whose name contains the separator cannot be part of `PATH`.
        if dir.is_absolute() && !dirs.contains(&dir) && std::env::join_paths([&dir]).is_ok() {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| path.unwrap_or_default().to_os_string())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const DOCK_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

    fn extended(path: Option<&str>, home: Option<&str>) -> String {
        with_macos_tool_dirs(path.map(OsStr::new), home.map(Path::new))
            .into_string()
            .expect("UTF-8 path")
    }

    #[test]
    fn tool_directories_follow_the_inherited_ones() {
        assert_eq!(
            extended(Some(DOCK_PATH), Some("/Users/a b")),
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin:/opt/local/bin:\
             /Users/a b/.local/bin:/Users/a b/.docker/bin:/Users/a b/.krew/bin:\
             /Users/a b/.rd/bin:/Users/a b/google-cloud-sdk/bin"
        );
    }

    #[test]
    fn known_directories_keep_their_place_and_are_not_repeated() {
        let once = extended(Some("/custom:/opt/homebrew/bin:/usr/bin"), Some("/Users/a"));
        assert!(once.starts_with("/custom:/opt/homebrew/bin:/usr/bin:/usr/local/bin:"));
        assert_eq!(once.matches("/opt/homebrew/bin").count(), 1);
        assert_eq!(extended(Some(&once), Some("/Users/a")), once);
    }

    #[test]
    fn missing_or_empty_path_never_adds_the_working_directory() {
        for path in [None, Some("")] {
            let result = extended(path, None);
            assert_eq!(
                result,
                format!("{DOCK_PATH}:/opt/homebrew/bin:/usr/local/bin:/opt/local/bin")
            );
        }
    }

    #[test]
    fn unusable_home_directories_are_skipped() {
        let without_home = extended(Some(DOCK_PATH), None);
        assert_eq!(extended(Some(DOCK_PATH), Some("relative")), without_home);
        assert_eq!(extended(Some(DOCK_PATH), Some("/Users/a:b")), without_home);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn other_systems_use_path_unchanged() {
        assert_eq!(executable_search_path(), std::env::var_os("PATH"));
    }
}
