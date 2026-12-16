//! A local stand-in for the TC patch servers, for watching the update flow without touching a
//! real installation.
//!
//! ```text
//! cargo run -p aetheryte-core --example fake_patch_server -- [<empty or fake game folder>]
//!     [--fresh] [--port 47800] [--rate <MiB per second, default 2>] [--self-test]
//! ```
//!
//! Without a folder it uses the default install folder the app suggests, such as
//! `%LOCALAPPDATA%\FINAL FANTASY XIV TC` on Windows.
//!
//! It turns the folder into a fake installation (version files at old versions and a placeholder
//! `game/ffxiv_dx11.exe`), writes `.aetheryte/patch-server` so Aetheryte checks and downloads
//! here, and serves four generated patches. With `--fresh` it leaves the folder empty instead,
//! so the app offers to install the game, and serves the whole chain from the base version.
//! It refuses folders that hold a real installation or anything else of yours. Every start
//! resets what it made, so the flow can be watched again.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha1::{Digest, Sha1};

const MARKER: &str = ".aetheryte/fake-installation";
/// The version the fake installation starts at; older patches only matter with `--fresh`.
const OLD: &str = "2026.01.01.0000.0000";
/// What the real server assumes for a repository the client does not mention.
const BASE: &str = "2012.01.01.0000.0000";
const BLOCK: usize = 1_000_000;
const BOUNDARY: &str = "477D80B1_38BC_41d4_8B48_5273ADB89CAC";

struct Patch {
    /// `game` or `exN`; also the version file it updates.
    repository: &'static str,
    version: &'static str,
    /// Request path, such as `/game/ex1/fa4e0001/D2026.02.01.0000.0000.patch`.
    path: String,
    url: String,
    bytes: Vec<u8>,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut game_dir = None;
    let (mut port, mut rate, mut self_test, mut fresh) = (47800u16, 2.0f64, false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => {
                port = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .expect("--port <number>")
            }
            "--rate" => {
                rate = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .expect("--rate <MiB/s>")
            }
            "--self-test" => self_test = true,
            "--fresh" => fresh = true,
            _ if game_dir.is_none() => game_dir = Some(PathBuf::from(arg)),
            other => panic!("unexpected argument {other}"),
        }
    }
    let game_dir = game_dir
        .or_else(|| aetheryte_core::region::Region::Taiwan.default_install_dir())
        .expect("usage: fake_patch_server [<game folder>] [--fresh] [--port N] [--rate MiB/s]");
    let game_dir = std::path::absolute(game_dir).unwrap();

    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind 127.0.0.1");
    let port = listener.local_addr().unwrap().port();
    let patches = Arc::new(build_patches(port));
    prepare_installation(&game_dir, port, fresh);
    let total: usize = patches.iter().map(|p| p.bytes.len()).sum();
    println!("Fake TC patch server on http://127.0.0.1:{port}");
    let what = if fresh {
        "Empty folder to install into"
    } else {
        "Fake installation"
    };
    println!("{what}: {}", game_dir.display());
    println!(
        "Serving {} patches, {:.1} MiB, at {rate} MiB/s; pick that folder as the game folder.",
        patches.len(),
        total as f64 / 1_048_576.0
    );

    let server = {
        let patches = Arc::clone(&patches);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let patches = Arc::clone(&patches);
                std::thread::spawn(move || {
                    if let Err(error) = serve(stream, &patches, rate) {
                        eprintln!("request failed: {error}");
                    }
                });
            }
        })
    };
    if self_test {
        run_self_test(&game_dir, fresh);
        return;
    }
    server.join().unwrap();
}

/// Checks, installs and checks again through the library, as the apps do.
fn run_self_test(game_dir: &Path, fresh: bool) {
    use aetheryte_core::patch::{self, InstallState, PatchRequest};
    let request = PatchRequest {
        region: Default::default(),
        game_dir: game_dir.to_owned(),
        install_game: fresh,
    };
    let before = patch::check(&request).expect("check");
    assert!(before.needs_patch);
    let expected = if fresh {
        InstallState::Empty
    } else {
        InstallState::Installed
    };
    assert_eq!(before.state, expected);
    println!(
        "needs {} patches, {} bytes",
        before.patches.len(),
        before.total_bytes
    );
    let mut stages = HashMap::<String, usize>::new();
    patch::install(&request, &mut |progress| {
        let value = serde_json::to_value(&progress).unwrap();
        *stages
            .entry(value["stage"].as_str().unwrap().to_owned())
            .or_default() += 1;
    })
    .expect("install");
    let after = patch::check(&request).expect("check again");
    assert!(!after.needs_patch);
    assert_eq!(after.state, InstallState::Installed);
    assert!(game_dir.join("game/ffxiv_dx11.exe").is_file());
    assert_eq!(
        after.installed.game.unwrap().to_string(),
        "2026.03.01.0000.0000"
    );
    let ex2 = game_dir.join("game/sqpack/ex2/ex2.ver");
    assert_eq!(fs::read_to_string(ex2).unwrap(), "2026.02.01.0000.0000");
    println!("self-test passed; progress events per stage: {stages:?}");
}

/// Refuses anything it did not make; otherwise (re)creates the fake installation at the old
/// versions, or with `fresh` an empty folder holding only its own files under `.aetheryte`.
fn prepare_installation(game_dir: &Path, port: u16, fresh: bool) {
    let marker = game_dir.join(MARKER);
    let foreign = fs::read_dir(game_dir).is_ok_and(|mut entries| {
        entries.any(|entry| entry.is_ok_and(|e| e.file_name() != ".aetheryte"))
    });
    if foreign && !marker.exists() {
        panic!(
            "{} holds files this server did not make; use an empty folder instead",
            game_dir.display()
        );
    }
    let game = game_dir.join("game");
    if fresh {
        let _ = fs::remove_dir_all(&game);
    } else {
        let _ = fs::remove_dir_all(game.join("sqpack"));
    }
    let _ = fs::remove_dir_all(game_dir.join(".aetheryte/patches"));
    let _ = fs::remove_file(game_dir.join(".aetheryte/installing"));
    fs::create_dir_all(game_dir.join(".aetheryte")).unwrap();
    fs::write(&marker, "created by fake_patch_server\n").unwrap();
    fs::write(
        game_dir.join(".aetheryte/patch-server"),
        format!("http://127.0.0.1:{port}\n"),
    )
    .unwrap();
    if fresh {
        return;
    }
    fs::create_dir_all(game.join("sqpack/ex1")).unwrap();
    fs::write(game.join("ffxivgame.ver"), OLD).unwrap();
    fs::write(game.join("sqpack/ex1/ex1.ver"), OLD).unwrap();
    if !game.join("ffxiv_dx11.exe").exists() {
        // Only lets the login button through; logging in with it cannot start a game.
        fs::write(game.join("ffxiv_dx11.exe"), "placeholder").unwrap();
    }
}

fn build_patches(port: u16) -> Vec<Patch> {
    // The 2025 patches are older than the fake installation, so only `--fresh` gets them.
    [
        ("game", "2025.01.01.0000.0000", 0x00, 4),
        ("ex1", "2025.01.01.0000.0000", 0x01, 2),
        ("game", "2026.02.01.0000.0000", 0x00, 5),
        ("game", "2026.03.01.0000.0000", 0x00, 3),
        ("ex1", "2026.02.01.0000.0000", 0x01, 4),
        ("ex2", "2026.02.01.0000.0000", 0x02, 4),
    ]
    .into_iter()
    .map(|(repository, version, expansion, mib)| {
        let folder = if repository == "game" {
            "game/fa4e0001".to_owned()
        } else {
            format!("game/{repository}/fa4e0001")
        };
        let path = format!("/{folder}/D{version}.patch");
        Patch {
            repository,
            version,
            url: format!("http://127.0.0.1:{port}{path}"),
            path,
            bytes: zipatch(version, expansion, mib),
        }
    })
    .collect()
}

/// A valid ZiPatch: SQPK `A` writes of pseudo-random data into one .dat file. The first game
/// patch also adds `ffxiv_dx11.exe`, as the real chain from the base version does.
fn zipatch(version: &str, expansion: u16, mib: usize) -> Vec<u8> {
    let mut out = b"\x91ZIPATCH\r\n\x1a\n".to_vec();
    chunk(&mut out, b"FHDR", &[0; 8]);
    sqpk(&mut out, b'T', &[0, 0, 0, 0, 0]);
    if expansion == 0 && version < OLD {
        add_file(
            &mut out,
            "ffxiv_dx11.exe",
            b"placeholder from fake_patch_server",
        );
    }
    let mut seed = version
        .bytes()
        .fold(expansion as u32 + 1, |a, b| a.wrapping_mul(31) ^ b as u32);
    for block in 0..mib {
        let data: Vec<u8> = (0..1 << 20)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        let mut rest = vec![0; 3];
        rest.extend(0x0au16.to_be_bytes());
        rest.extend((expansion << 8).to_be_bytes());
        rest.extend(0u32.to_be_bytes());
        rest.extend(((block << 20) as u32 / 128).to_be_bytes());
        rest.extend(((1u32 << 20) / 128).to_be_bytes());
        rest.extend(0u32.to_be_bytes());
        rest.extend(data);
        sqpk(&mut out, b'A', &rest);
    }
    chunk(&mut out, b"EOF_", &[]);
    out
}

/// SQPK `F` `A`: adds a file below `game/` in stored (uncompressed) blocks.
fn add_file(out: &mut Vec<u8>, path: &str, content: &[u8]) {
    let mut rest = vec![b'A', 0, 0];
    rest.extend(0u64.to_be_bytes());
    rest.extend((content.len() as u64).to_be_bytes());
    rest.extend(((path.len() + 1) as u32).to_be_bytes());
    rest.extend([0; 4]);
    rest.extend(path.as_bytes());
    rest.push(0);
    for piece in content.chunks(16_000) {
        let start = rest.len();
        rest.extend(16u32.to_le_bytes());
        rest.extend([0; 4]);
        rest.extend(32_000u32.to_le_bytes());
        rest.extend((piece.len() as u32).to_le_bytes());
        rest.extend(piece);
        rest.resize(start + ((piece.len() + 16 + 127) & !127), 0);
    }
    sqpk(out, b'F', &rest);
}

fn sqpk(out: &mut Vec<u8>, command: u8, rest: &[u8]) {
    let mut body = ((rest.len() + 5) as u32).to_be_bytes().to_vec();
    body.push(command);
    body.extend_from_slice(rest);
    chunk(out, b"SQPK", &body);
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(kind);
    out.extend(body);
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(body);
    out.extend(crc.finalize().to_be_bytes());
}

fn serve(stream: TcpStream, patches: &[Patch], rate: f64) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (
        parts.next().unwrap_or(""),
        parts.next().unwrap_or("").to_owned(),
    );
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let mut stream = stream;
    match headers.get("range") {
        Some(range) => println!("{method} {path} ({range})"),
        None => println!("{method} {path}"),
    }
    match method {
        "POST" => version_check(&mut stream, &path, &String::from_utf8_lossy(&body), patches),
        "GET" => download(&mut stream, &path, headers.get("range"), patches, rate),
        _ => respond(&mut stream, "405 Method Not Allowed", &[], b""),
    }
}

/// Answers like the TC server: 204 when current, else every newer patch per repository.
fn version_check(
    stream: &mut TcpStream,
    path: &str,
    body: &str,
    patches: &[Patch],
) -> std::io::Result<()> {
    let Some(game) = path
        .strip_prefix("/http/win32/ffxivtc_release_tc_game/")
        .map(|rest| rest.trim_end_matches('/'))
    else {
        return respond(stream, "404 Not Found", &[], b"");
    };
    let mut installed = HashMap::from([("game".to_owned(), game.to_owned())]);
    for line in body.lines() {
        if let Some((repository, version)) = line.split_once('\t') {
            installed.insert(repository.to_owned(), version.to_owned());
        }
    }
    let rows: Vec<String> = patches
        .iter()
        .filter(|p| p.version > installed.get(p.repository).map_or(BASE, |v| v.as_str()))
        .map(|p| {
            let hashes: Vec<String> = p
                .bytes
                .chunks(BLOCK)
                .map(|block| {
                    Sha1::digest(block)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect()
                })
                .collect();
            format!(
                "{}\t{}\t1\t1\t{}\tsha1\t{BLOCK}\t{}\t{}",
                p.bytes.len(),
                p.bytes.len(),
                p.version,
                hashes.join(","),
                p.url
            )
        })
        .collect();
    if rows.is_empty() {
        return respond(stream, "204 No Content", &[], b"");
    }
    let text = format!(
        "--{BOUNDARY}\r\nContent-Type: application/octet-stream\r\n\r\n{}\r\n--{BOUNDARY}--\r\n",
        rows.join("\r\n")
    );
    let content_type = format!("multipart/mixed; boundary={BOUNDARY}");
    respond(
        stream,
        "200 OK",
        &[("Content-Type", &content_type)],
        text.as_bytes(),
    )
}

/// Serves a patch with `Range` support, throttled so the progress bar can be watched.
fn download(
    stream: &mut TcpStream,
    path: &str,
    range: Option<&String>,
    patches: &[Patch],
    rate: f64,
) -> std::io::Result<()> {
    let Some(patch) = patches.iter().find(|p| p.path == path) else {
        return respond(stream, "404 Not Found", &[], b"");
    };
    let size = patch.bytes.len();
    let from = range
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.trim_end_matches('-').parse::<usize>().ok())
        .filter(|&from| from < size);
    let (status, start) = match from {
        Some(from) => ("206 Partial Content", from),
        None => ("200 OK", 0),
    };
    let content_range = format!("bytes {start}-{}/{size}", size - 1);
    let length = (size - start).to_string();
    let mut headers = vec![
        ("Content-Length", length.as_str()),
        ("Accept-Ranges", "bytes"),
    ];
    if from.is_some() {
        headers.push(("Content-Range", &content_range));
    }
    write_head(stream, status, &headers)?;
    let started = Instant::now();
    let per_second = rate * 1_048_576.0;
    let mut sent = 0usize;
    for piece in patch.bytes[start..].chunks(64 * 1024) {
        stream.write_all(piece)?;
        sent += piece.len();
        let due = Duration::from_secs_f64(sent as f64 / per_second);
        if let Some(wait) = due.checked_sub(started.elapsed()) {
            std::thread::sleep(wait);
        }
    }
    Ok(())
}

fn respond(
    stream: &mut TcpStream,
    status: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let length = body.len().to_string();
    let mut all = headers.to_vec();
    all.push(("Content-Length", &length));
    write_head(stream, status, &all)?;
    stream.write_all(body)
}

fn write_head(
    stream: &mut TcpStream,
    status: &str,
    headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())
}
