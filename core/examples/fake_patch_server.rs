//! A local stand-in for the TC patch servers, for watching the update flow without touching a
//! real installation.
//!
//! ```text
//! cargo run -p aetheryte-core --example fake_patch_server -- <empty or fake game folder>
//!     [--port 47800] [--rate <MiB per second, default 2>] [--self-test]
//! ```
//!
//! It turns the folder into a fake installation (version files at old versions and a placeholder
//! `game/ffxiv_dx11.exe`), writes `.aetheryte/patch-server` so Aetheryte checks and downloads
//! here, and serves four generated patches. It refuses folders that hold a real installation.
//! Every start resets the fake versions, so the update can be watched again.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha1::{Digest, Sha1};

const MARKER: &str = ".aetheryte/fake-installation";
const BASE: &str = "2026.01.01.0000.0000";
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
    let (mut port, mut rate, mut self_test) = (47800u16, 2.0f64, false);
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
            _ if game_dir.is_none() => game_dir = Some(PathBuf::from(arg)),
            other => panic!("unexpected argument {other}"),
        }
    }
    let game_dir =
        game_dir.expect("usage: fake_patch_server <game folder> [--port N] [--rate MiB/s]");
    let game_dir = std::path::absolute(game_dir).unwrap();

    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind 127.0.0.1");
    let port = listener.local_addr().unwrap().port();
    let patches = Arc::new(build_patches(port));
    prepare_installation(&game_dir, port);
    let total: usize = patches.iter().map(|p| p.bytes.len()).sum();
    println!("Fake TC patch server on http://127.0.0.1:{port}");
    println!("Fake installation: {}", game_dir.display());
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
        run_self_test(&game_dir);
        return;
    }
    server.join().unwrap();
}

/// Checks, installs and checks again through the library, as the apps do.
fn run_self_test(game_dir: &Path) {
    use aetheryte_core::patch::{self, PatchRequest};
    let request = PatchRequest {
        region: Default::default(),
        game_dir: game_dir.to_owned(),
        install_game: false,
    };
    let before = patch::check(&request).expect("check");
    assert!(before.needs_patch);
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
    assert_eq!(
        after.installed.game.unwrap().to_string(),
        "2026.03.01.0000.0000"
    );
    let ex2 = game_dir.join("game/sqpack/ex2/ex2.ver");
    assert_eq!(fs::read_to_string(ex2).unwrap(), "2026.02.01.0000.0000");
    println!("self-test passed; progress events per stage: {stages:?}");
}

/// Refuses real installations; otherwise (re)creates the fake one at the old versions.
fn prepare_installation(game_dir: &Path, port: u16) {
    let marker = game_dir.join(MARKER);
    if game_dir.join("game/ffxivgame.ver").exists() && !marker.exists() {
        panic!(
            "{} holds a real installation; use an empty folder instead",
            game_dir.display()
        );
    }
    let game = game_dir.join("game");
    let _ = fs::remove_dir_all(game.join("sqpack"));
    let _ = fs::remove_dir_all(game_dir.join(".aetheryte/patches"));
    fs::create_dir_all(game.join("sqpack/ex1")).unwrap();
    fs::create_dir_all(game_dir.join(".aetheryte")).unwrap();
    fs::write(&marker, "created by fake_patch_server\n").unwrap();
    fs::write(game.join("ffxivgame.ver"), BASE).unwrap();
    fs::write(game.join("sqpack/ex1/ex1.ver"), BASE).unwrap();
    if !game.join("ffxiv_dx11.exe").exists() {
        // Only lets the login button through; logging in with it cannot start a game.
        fs::write(game.join("ffxiv_dx11.exe"), "placeholder").unwrap();
    }
    fs::write(
        game_dir.join(".aetheryte/patch-server"),
        format!("http://127.0.0.1:{port}\n"),
    )
    .unwrap();
}

fn build_patches(port: u16) -> Vec<Patch> {
    [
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

/// A valid ZiPatch: SQPK `A` writes of pseudo-random data into one .dat file, then a version file.
fn zipatch(version: &str, expansion: u16, mib: usize) -> Vec<u8> {
    let mut out = b"\x91ZIPATCH\r\n\x1a\n".to_vec();
    chunk(&mut out, b"FHDR", &[0; 8]);
    sqpk(&mut out, b'T', &[0, 0, 0, 0, 0]);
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
