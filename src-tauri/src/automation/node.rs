use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub struct NodeSearch<'a> {
    pub saved: &'a str,
    pub path_var: Option<&'a OsStr>,
    pub home: Option<&'a Path>,
    pub nvm_version: Option<&'a str>,
}

fn exe() -> &'static str {
    if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }
}

pub fn node_candidates(search: &NodeSearch) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut add = |path: PathBuf| {
        if !found.contains(&path) {
            found.push(path);
        }
    };
    let saved = search.saved.trim();
    if !saved.is_empty() {
        add(PathBuf::from(saved));
    }
    if let Some(path_var) = search.path_var {
        for dir in std::env::split_paths(path_var).filter(|dir| !dir.as_os_str().is_empty()) {
            add(dir.join(exe()));
        }
    }
    add(PathBuf::from("/opt/homebrew/bin/node"));
    add(PathBuf::from("/usr/local/opt/node/bin/node"));
    if let Some(home) = search.home {
        if let Some(version) = search.nvm_version {
            add(home.join(".nvm/versions/node").join(version).join("bin/node"));
        }
        add(home.join(".volta/bin/node"));
    }
    add(PathBuf::from("/usr/local/bin/node"));
    found
}

fn version_key(name: &str) -> Vec<u64> {
    name.trim_start_matches('v').split('.').map(|part| part.parse().unwrap_or(0)).collect()
}

pub fn pick_nvm_version(alias: Option<&str>, installed: &[String]) -> Option<String> {
    let wanted = alias.map(str::trim).map(|alias| alias.trim_start_matches('v')).filter(|alias| alias.chars().next().is_some_and(|c| c.is_ascii_digit()));
    installed
        .iter()
        .filter(|name| {
            wanted.is_none_or(|wanted| {
                let name = name.trim_start_matches('v');
                name == wanted || name.starts_with(&format!("{wanted}."))
            })
        })
        .max_by_key(|name| version_key(name))
        .or_else(|| installed.iter().max_by_key(|name| version_key(name)))
        .cloned()
}

fn nvm_version(home: &Path) -> Option<String> {
    let nvm = home.join(".nvm");
    let installed: Vec<String> = std::fs::read_dir(nvm.join("versions/node"))
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with('v'))
        .collect();
    let alias = std::fs::read_to_string(nvm.join("alias/default")).ok();
    pick_nvm_version(alias.as_deref(), &installed)
}

fn runnable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && executable(&meta))
}

#[cfg(unix)]
fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &std::fs::Metadata) -> bool {
    true
}

pub fn find_node(saved: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let nvm = home.as_deref().and_then(nvm_version);
    let path_var = std::env::var_os("PATH");
    node_candidates(&NodeSearch { saved, path_var: path_var.as_deref(), home: home.as_deref(), nvm_version: nvm.as_deref() })
        .into_iter()
        .find(|path| runnable(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search<'a>(saved: &'a str, path: Option<&'a str>, nvm: Option<&'a str>) -> NodeSearch<'a> {
        NodeSearch { saved, path_var: path.map(OsStr::new), home: Some(Path::new("/Users/sam")), nvm_version: nvm }
    }

    fn paths(list: Vec<PathBuf>) -> Vec<String> {
        list.into_iter().map(|path| path.display().to_string()).collect()
    }

    #[test]
    fn lookup_goes_saved_then_path_then_the_usual_places() {
        let list = paths(node_candidates(&search("/custom/node", Some("/a/bin:/b/bin"), Some("v20.11.0"))));
        assert_eq!(
            list,
            [
                "/custom/node",
                "/a/bin/node",
                "/b/bin/node",
                "/opt/homebrew/bin/node",
                "/usr/local/opt/node/bin/node",
                "/Users/sam/.nvm/versions/node/v20.11.0/bin/node",
                "/Users/sam/.volta/bin/node",
                "/usr/local/bin/node",
            ]
        );
    }

    #[test]
    fn nothing_saved_and_no_path_still_checks_the_usual_places() {
        let list = paths(node_candidates(&search("  ", None, None)));
        assert_eq!(list.first().map(String::as_str), Some("/opt/homebrew/bin/node"));
        assert!(list.contains(&"/Users/sam/.volta/bin/node".to_string()));
        assert_eq!(list.last().map(String::as_str), Some("/usr/local/bin/node"));
        assert!(!list.iter().any(|path| path.contains(".nvm")));
    }

    #[test]
    fn a_path_entry_that_repeats_a_usual_place_is_listed_once() {
        let list = paths(node_candidates(&search("", Some("/opt/homebrew/bin:/usr/local/bin"), None)));
        assert_eq!(list.iter().filter(|path| path.as_str() == "/opt/homebrew/bin/node").count(), 1);
        assert_eq!(list.iter().filter(|path| path.as_str() == "/usr/local/bin/node").count(), 1);
        assert_eq!(list.first().map(String::as_str), Some("/opt/homebrew/bin/node"));
    }

    #[test]
    fn nvm_uses_its_default_version_or_the_newest() {
        let installed: Vec<String> = ["v18.19.0", "v20.11.0", "v20.9.0", "v9.0.0"].map(String::from).to_vec();
        assert_eq!(pick_nvm_version(Some("20\n"), &installed).as_deref(), Some("v20.11.0"));
        assert_eq!(pick_nvm_version(Some("v18.19.0"), &installed).as_deref(), Some("v18.19.0"));
        assert_eq!(pick_nvm_version(Some("lts/*"), &installed).as_deref(), Some("v20.11.0"));
        assert_eq!(pick_nvm_version(None, &installed).as_deref(), Some("v20.11.0"));
        assert_eq!(pick_nvm_version(Some("22"), &installed).as_deref(), Some("v20.11.0"));
        assert_eq!(pick_nvm_version(None, &[]), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_without_an_execute_bit_is_not_runnable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("solar-hub-node-runnable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("node");
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!runnable(&file));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(runnable(&file));
        assert!(!runnable(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
