//! The TC patch server: one pre-login POST lists every patch the installation still needs.

use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::Client;
use url::Url;

use super::version::{GameVersion, InstalledVersions, Repository};
use super::{Endpoints, PatchError, PatchFile};

const CHECK_PATH: &str = "/http/win32/ffxivtc_release_tc_game";

/// Plain HTTP only for the check: port 443 on that host refuses connections (2026-12-16).
pub(super) fn endpoints() -> Endpoints {
    Endpoints {
        check_base: "http://patch-gamever.ffxiv.com.tw".into(),
        download_host: "patch-dl.ffxiv.com.tw".into(),
        download_port: None,
        https: true,
    }
}

pub(super) fn fetch(
    installed: &InstalledVersions,
    endpoints: &Endpoints,
) -> Result<Vec<PatchFile>, PatchError> {
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| PatchError::Network(e.to_string()))?;
    let game = installed.get(Repository::Game);
    let response = client
        .post(format!("{}{CHECK_PATH}/{game}/", endpoints.check_base))
        .header("X-Hash-Check", "enabled")
        .body(request_body(installed))
        .send()
        .map_err(|e| PatchError::Network(e.to_string()))?;
    match response.status() {
        StatusCode::NO_CONTENT => Ok(Vec::new()),
        StatusCode::OK => {
            let text = response
                .text()
                .map_err(|e| PatchError::Network(e.to_string()))?;
            parse_list(&text, installed, endpoints)
        }
        status => Err(PatchError::Network(format!(
            "patch server answered HTTP {}",
            status.as_u16()
        ))),
    }
}

/// A blank line, then `exN<TAB>version` for every expansion that has a version file.
pub(super) fn request_body(installed: &InstalledVersions) -> String {
    let mut body = String::from("\n");
    for (n, version) in &installed.expansions {
        body.push_str(&format!("ex{n}\t{version}\n"));
    }
    body
}

/// Reads the multipart list. Each patch is one line of 9 tab-separated fields:
/// size, installed size, file count, part count, version, `sha1`, block size, block hashes, URL.
pub(super) fn parse_list(
    text: &str,
    installed: &InstalledVersions,
    endpoints: &Endpoints,
) -> Result<Vec<PatchFile>, PatchError> {
    let mut patches: Vec<PatchFile> = Vec::new();
    let mut rows = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
        if fields.len() < 6 {
            continue;
        }
        rows += 1;
        let Some(patch) = parse_row(&fields, endpoints)? else {
            continue;
        };
        // Lists are per repository in ascending order; keep only what is newer than what is
        // installed or already queued, so a stale or replayed row cannot roll anything back.
        let newest = patches
            .iter()
            .rev()
            .find(|p| p.repository == patch.repository)
            .map(|p| p.version)
            .unwrap_or_else(|| installed.get(patch.repository));
        if patch.version > newest {
            patches.push(patch);
        }
    }
    if rows == 0 {
        return Err(PatchError::BadList(
            "no patch rows in the server's answer".into(),
        ));
    }
    Ok(patches)
}

fn parse_row(fields: &[&str], endpoints: &Endpoints) -> Result<Option<PatchFile>, PatchError> {
    let bad = |what: &str| PatchError::BadList(format!("{what}: {}", fields.join("\t")));
    let (hash_fields, url) = match fields.len() {
        9 => (Some(&fields[5..8]), fields[8]),
        6 => (None, fields[5]),
        _ => return Err(bad("unexpected field count")),
    };
    let size: u64 = fields[0].parse().map_err(|_| bad("bad size"))?;
    let installed_size: u64 = fields[1].parse().map_err(|_| bad("bad installed size"))?;
    let version: GameVersion = fields[4].parse().map_err(|_| bad("bad version"))?;
    let mut url = Url::parse(url).map_err(|_| bad("bad URL"))?;
    if url.host_str() != Some(endpoints.download_host.as_str())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() != endpoints.download_port
        || url.query().is_some()
    {
        return Err(bad("URL is not on the patch host"));
    }
    if endpoints.https {
        url.set_scheme("https").map_err(|_| bad("bad URL"))?;
    }
    let segments: Vec<&str> = url
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    let (repository, name) = match segments.as_slice() {
        ["game", _, name] => (Repository::Game, *name),
        ["game", ex, _, name] => {
            let n = ex
                .strip_prefix("ex")
                .and_then(|n| n.parse::<u8>().ok())
                .filter(|n| (1..=9).contains(n))
                .ok_or_else(|| bad("unknown expansion"))?;
            (Repository::Expansion(n), *name)
        }
        // TC's boot folder is updated by the official launcher itself, not by this list.
        ["boot", ..] => return Ok(None),
        _ => return Err(bad("unknown patch path")),
    };
    // The list travels over plain HTTP; tying the name to the version stops a tampered list
    // from passing one genuine patch off as another version.
    if name != format!("D{version}.patch") && name != format!("H{version}.patch") {
        return Err(bad("file name does not match its version"));
    }
    let (block_size, hashes) = match hash_fields {
        Some([kind, block, hashes]) => {
            if *kind != "sha1" {
                return Err(bad("unsupported hash type"));
            }
            let block: u64 = block.parse().map_err(|_| bad("bad hash block size"))?;
            let hashes: Vec<String> = hashes.split(',').map(str::to_ascii_lowercase).collect();
            let valid = |h: &String| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit());
            if block == 0
                || size.div_ceil(block) != hashes.len() as u64
                || !hashes.iter().all(valid)
            {
                return Err(bad("hash list does not cover the file"));
            }
            (block, hashes)
        }
        _ => (0, Vec::new()),
    };
    Ok(Some(PatchFile {
        repository,
        version,
        name: name.to_owned(),
        url: url.into(),
        size,
        installed_size,
        block_size,
        hashes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(game: &str, expansions: &[(u8, &str)]) -> InstalledVersions {
        InstalledVersions {
            game: Some(game.parse().unwrap()),
            expansions: expansions
                .iter()
                .map(|(n, v)| (*n, v.parse().unwrap()))
                .collect(),
            boot: None,
        }
    }

    /// Shape of a real answer (2026-12-16), with hashes shortened to one block each.
    fn answer(rows: &[&str]) -> String {
        let boundary = "477D80B1_38BC_41d4_8B48_5273ADB89CAC";
        let mut text = format!(
            "--{boundary}\r\nContent-Type: application/octet-stream\r\n\
             Content-Location: ffxivpatch/0b90d03e/metainfo/2026.11.02.0000.0000.http\r\n\
             X-Patch-Length: 1\r\n\r\n"
        );
        for row in rows {
            text.push_str(row);
            text.push_str("\r\n");
        }
        text.push_str(&format!("--{boundary}--\r\n"));
        text
    }

    fn row(size: u64, version: &str, path: &str) -> String {
        let hashes =
            vec!["63214ecf784492d60395b9172b8b8ba4a220f313"; size.div_ceil(50_000_000) as usize];
        format!(
            "{size}\t57979501420\t75\t12\t{version}\tsha1\t50000000\t{}\thttp://patch-dl.ffxiv.com.tw/{path}/D{version}.patch",
            hashes.join(",")
        )
    }

    #[test]
    #[ignore = "talks to the live TC patch server"]
    fn live_server_lists_patches_for_an_old_install() {
        let old = installed("2026.11.02.0000.0000", &[(1, "2026.08.31.0000.0000")]);
        let list = fetch(&old, &endpoints()).unwrap();
        assert_eq!(list[0].repository, Repository::Game);
        assert!(
            list.iter()
                .all(|p| p.url.starts_with("https://patch-dl.ffxiv.com.tw/"))
        );
        assert!(
            list.iter()
                .any(|p| p.repository == Repository::Expansion(5))
        );
        let latest = |r| {
            list.iter()
                .filter(|p| p.repository == r)
                .map(|p| p.version)
                .max()
                .unwrap()
        };
        let current = InstalledVersions {
            game: Some(latest(Repository::Game)),
            expansions: (1..=5)
                .map(|n| (n, latest(Repository::Expansion(n))))
                .collect(),
            boot: None,
        };
        assert_eq!(fetch(&current, &endpoints()).unwrap(), Vec::new());
    }

    #[test]
    fn builds_request_body_from_installed_expansions() {
        let i = installed(
            "2026.11.02.0000.0000",
            &[(1, "2026.08.31.0000.0000"), (3, "2026.11.05.0000.0000")],
        );
        assert_eq!(
            request_body(&i),
            "\nex1\t2026.08.31.0000.0000\nex3\t2026.11.05.0000.0000\n"
        );
    }

    #[test]
    fn parses_list_in_order_and_skips_installed_rows() {
        let i = installed("2026.11.02.0000.0000", &[(1, "2026.08.31.0000.0000")]);
        let text = answer(&[
            &row(21_381_086, "2026.11.05.0000.0000", "game/0b90d03e"),
            &row(114_712, "2026.08.31.0000.0000", "game/ex1/be3c0f25"),
            &row(167_912, "2026.10.26.0000.0000", "game/ex1/be3c0f25"),
            &row(167_912, "2026.10.26.0000.0000", "game/ex1/be3c0f25"),
            &row(120_000_000, "2025.05.29.0000.0000", "game/ex2/27355e9f"),
            &row(100, "2026.01.01.0000.0000", "boot/2b5cbc63"),
        ]);
        let list = parse_list(&text, &i, &endpoints()).unwrap();
        let summary: Vec<_> = list
            .iter()
            .map(|p| {
                (
                    p.repository.to_string(),
                    p.version.to_string(),
                    p.hashes.len(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("game".into(), "2026.11.05.0000.0000".into(), 1),
                ("ex1".into(), "2026.10.26.0000.0000".into(), 1),
                ("ex2".into(), "2025.05.29.0000.0000".into(), 3),
            ]
        );
        assert!(
            list[0]
                .url
                .starts_with("https://patch-dl.ffxiv.com.tw/game/0b90d03e/")
        );
        assert_eq!(list[2].block_size, 50_000_000);
    }

    #[test]
    fn rejects_rows_that_could_redirect_or_mislabel_downloads() {
        let i = installed("2026.11.02.0000.0000", &[]);
        let good = row(10, "2026.11.05.0000.0000", "game/0b90d03e");
        for bad in [
            good.replace("patch-dl.ffxiv.com.tw", "evil.example"),
            good.replace("patch-dl.ffxiv.com.tw", "patch-dl.ffxiv.com.tw:8080"),
            good.replace("/D2026.11.05", "/D2026.11.06"),
            good.replace("/game/0b90d03e/", "/game/ex1/../../x/"),
            good.replace("sha1", "md5"),
            good.replace("\t50000000\t", "\t0\t"),
            good.replace("63214ecf", "zz214ecf"),
            good.replace("2026.11.05.0000.0000\tsha1", "2026.11.5.0000.0000\tsha1"),
        ] {
            assert!(
                parse_list(&answer(&[&bad]), &i, &endpoints()).is_err(),
                "{bad}"
            );
        }
        assert!(matches!(
            parse_list("<html>oops</html>", &i, &endpoints()),
            Err(PatchError::BadList(_))
        ));
        // A list that covers the file with too few block hashes is not trusted either.
        let short = row(120_000_000, "2026.11.05.0000.0000", "game/0b90d03e").replacen(
            "63214ecf784492d60395b9172b8b8ba4a220f313,",
            "",
            1,
        );
        assert!(parse_list(&answer(&[&short]), &i, &endpoints()).is_err());
    }
}
