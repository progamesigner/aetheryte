//! The apps and the shared texts agree: every key the code names exists, and no app keeps words of its own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aetheryte_core::text::{Language, Platform, texts};

/// Names that look like keys but are GTK actions.
const ACTIONS: [&str; 2] = ["app.preferences", "app.account"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn sources(dirs: &[&str]) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut dirs: Vec<PathBuf> = dirs.iter().map(|dir| root().join(dir)).collect();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() {
                if !["Tests", "bin", "obj"].iter().any(|skip| name == *skip) {
                    dirs.push(path);
                }
            } else if path.extension().is_some_and(|ext| {
                ["rs", "swift", "cs", "xaml"]
                    .iter()
                    .any(|kind| ext == *kind)
            }) {
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text.split("#[cfg(test)]").next().unwrap();
                let code = code
                    .lines()
                    .filter(|line| {
                        let line = line.trim_start();
                        !line.starts_with("//") && !line.starts_with("<!--")
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                found.push((path, code));
            }
        }
    }
    found
}

fn apps() -> [(Platform, Vec<(PathBuf, String)>); 3] {
    [
        (Platform::Linux, sources(&["linux/src"])),
        (Platform::Mac, sources(&["macos/Sources"])),
        (Platform::Win, sources(&["windows"])),
    ]
}

fn is_key(word: &str) -> bool {
    word.contains('.')
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
}

/// Every quoted word in the code that reads like a key of a known group.
fn keys(code: &str, groups: &BTreeSet<&str>) -> BTreeSet<String> {
    code.split('"')
        .filter(|word| is_key(word) && !ACTIONS.contains(word))
        .filter(|word| groups.contains(word.split('.').next().unwrap()))
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_key_the_apps_name_has_a_text() {
    for (platform, files) in apps() {
        let texts = texts(Language::Chinese, platform);
        let groups: BTreeSet<_> = texts.keys().map(|k| k.split('.').next().unwrap()).collect();
        for (path, code) in files {
            for key in keys(&code, &groups) {
                assert!(
                    texts.contains_key(key.as_str()),
                    "{key} in {}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn no_app_has_chinese_of_its_own() {
    for (_, files) in apps() {
        for (path, code) in files {
            for line in code.lines() {
                let code = line.split(" // ").next().unwrap();
                assert!(
                    !code.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                    "{}: {}",
                    path.display(),
                    line.trim()
                );
            }
        }
    }
}

#[test]
fn every_text_is_used() {
    let core = sources(&["core/src"]);
    let apps = apps();
    let named = |files: &[(PathBuf, String)], quoted: &str| {
        files.iter().any(|(_, code)| code.contains(quoted))
    };
    let mut unused = BTreeSet::new();
    for (platform, _) in &apps {
        for key in texts(Language::Chinese, *platform).keys() {
            let quoted = format!("\"{key}\"");
            if !named(&core, &quoted) && !apps.iter().any(|(_, files)| named(files, &quoted)) {
                unused.insert(key.to_string());
            }
        }
    }
    assert!(unused.is_empty(), "{unused:#?}");
}
