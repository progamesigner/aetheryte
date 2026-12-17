//! Build entry point for every platform: `cargo xtask <web|macos|windows|linux>`.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "usage: cargo xtask <task>

tasks:
  web               build the Svelte login page into web/dist
  macos [--debug]   build macos/dist/Aetheryte.app
  windows           build windows/dist/Aetheryte-<version>-windows-x64-setup.exe
  linux             build linux/dist/aetheryte and stage the login page

env:
  CODESIGN_IDENTITY  macOS signing identity (default: ad-hoc)
  DOTNET             dotnet executable when it is not on PATH
  ISCC               Inno Setup compiler (default: the Inno Setup 6 install folder)";

/// Must match `platforms` in macos/Package.swift, or ring's C objects target the SDK version.
const MACOS_DEPLOYMENT_TARGET: &str = "15.0";

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["web"] => web(),
        ["macos"] => macos("release"),
        ["macos", "--debug"] => macos("debug"),
        ["windows"] => windows(),
        ["linux"] => linux(),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace")
        .to_path_buf()
}

fn web() -> Result {
    let dir = repo().join("web");
    if found("bun") {
        run(Command::new("bun")
            .args(["install", "--frozen-lockfile"])
            .current_dir(&dir))?;
        run(Command::new("bun").args(["run", "build"]).current_dir(&dir))?;
    } else if dir.join("dist/index.html").is_file() {
        eprintln!("xtask: bun not found, reusing the existing web/dist");
    } else {
        return Err("bun not found and web/dist is missing: install bun or copy web/dist".into());
    }
    Ok(())
}

fn ffi() -> Result {
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .args(["build", "--release", "--package", "aetheryte-ffi"])
        .current_dir(repo());
    if cfg!(target_os = "macos") {
        cargo.env("MACOSX_DEPLOYMENT_TARGET", MACOS_DEPLOYMENT_TARGET);
    }
    run(&mut cargo)
}

fn macos(config: &str) -> Result {
    let repo = repo();
    let here = repo.join("macos");
    ffi()?;
    // Only the static library is staged, so the Swift linker can never pick the dylib.
    let staged = here.join(".ffi/lib");
    fs::create_dir_all(&staged).map_err(io_err(&staged))?;
    copy(
        &repo.join("target/release/libaetheryte_ffi.a"),
        &staged.join("libaetheryte_ffi.a"),
    )?;
    web()?;

    let swift = |extra: &[&str]| {
        let mut cmd = Command::new("swift");
        cmd.args(["build", "--package-path"]).arg(&here);
        cmd.args(["-c", config, "--product", "Aetheryte"])
            .args(extra);
        cmd
    };
    run(&mut swift(&[]))?;
    let bin = PathBuf::from(output(&mut swift(&["--show-bin-path"]))?);

    let app = here.join("dist/Aetheryte.app");
    if app.exists() {
        fs::remove_dir_all(&app).map_err(io_err(&app))?;
    }
    let contents = app.join("Contents");
    fs::create_dir_all(contents.join("MacOS")).map_err(io_err(&contents))?;
    copy(&bin.join("Aetheryte"), &contents.join("MacOS/Aetheryte"))?;
    copy(&here.join("Info.plist"), &contents.join("Info.plist"))?;
    copy_dir(&repo.join("web/dist"), &contents.join("Resources/web"))?;
    copy(
        &here.join("AppIcon.icns"),
        &contents.join("Resources/AppIcon.icns"),
    )?;
    copy(
        &repo.join("assets/icon/aetheryte-symbolic.svg"),
        &contents.join("Resources/MenuBarIcon.svg"),
    )?;
    let identity = env::var("CODESIGN_IDENTITY").unwrap_or_else(|_| "-".into());
    run(Command::new("codesign")
        .args(["--force", "--sign", &identity])
        .arg(&app))?;
    println!("{}", app.display());
    Ok(())
}

fn windows() -> Result {
    let repo = repo();
    ffi()?;
    web()?;
    let version = env!("CARGO_PKG_VERSION");
    let dist = repo.join("windows").join("dist");
    let app = dist.join("app");
    if app.exists() {
        fs::remove_dir_all(&app).map_err(io_err(&app))?;
    }
    let dotnet = env::var_os("DOTNET").unwrap_or_else(|| "dotnet".into());
    run(Command::new(dotnet)
        .args([
            "publish",
            "windows/Aetheryte.Windows.csproj",
            "-c",
            "Release",
        ])
        .args(["-r", "win-x64", "-p:Platform=x64"])
        .arg(format!("-p:Version={version}"))
        .arg("-o")
        .arg(&app)
        .current_dir(&repo))?;
    let iscc = env::var_os("ISCC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe"));
    if !iscc.is_file() {
        eprintln!("xtask: Inno Setup not found, so no installer; set ISCC to build one");
        println!("{}", app.join("Aetheryte.exe").display());
        return Ok(());
    }
    run(Command::new(&iscc)
        .arg(format!("/DAppVersion={version}"))
        .arg(format!("/DSourceDir={}", app.display()))
        .arg(format!("/O{}", dist.display()))
        .arg(repo.join("windows/installer/Aetheryte.iss")))?;
    let setup = dist.join(format!("Aetheryte-{version}-windows-x64-setup.exe"));
    println!("{}", setup.display());
    Ok(())
}

fn linux() -> Result {
    if !cfg!(target_os = "linux") {
        return Err("the Linux launcher must be built on Linux".into());
    }
    web()?;
    let repo = repo();
    run(
        Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .args([
                "build",
                "--release",
                "--locked",
                "--package",
                "aetheryte-linux",
            ])
            .current_dir(&repo),
    )?;
    let dist = repo.join("linux/dist");
    fs::create_dir_all(&dist).map_err(io_err(&dist))?;
    copy(
        &repo.join("target/release/aetheryte"),
        &dist.join("aetheryte"),
    )?;
    copy_dir(&repo.join("web/dist"), &dist.join("web"))?;
    // The same share/ layout the Flatpak installs, so the tarball carries its icon and launcher.
    let share = dist.join("share");
    for (from, to) in [
        (
            "linux/com.progamesigner.Aetheryte.desktop",
            "applications/com.progamesigner.Aetheryte.desktop",
        ),
        (
            "assets/icon/aetheryte.svg",
            "icons/hicolor/scalable/apps/com.progamesigner.Aetheryte.svg",
        ),
        (
            "assets/icon/aetheryte-symbolic.svg",
            "icons/hicolor/symbolic/apps/com.progamesigner.Aetheryte-symbolic.svg",
        ),
    ] {
        let to = share.join(to);
        let parent = to.parent().expect("a share/ path has a folder");
        fs::create_dir_all(parent).map_err(io_err(parent))?;
        copy(&repo.join(from), &to)?;
    }
    println!("{}", dist.join("aetheryte").display());
    Ok(())
}

fn found(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

fn run(cmd: &mut Command) -> Result {
    eprintln!("xtask: {}", describe(cmd));
    let status = cmd
        .status()
        .map_err(|e| format!("{}: {e}", describe(cmd)))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} failed with {status}", describe(cmd)))
    }
}

fn output(cmd: &mut Command) -> Result<String> {
    let out = cmd
        .output()
        .map_err(|e| format!("{}: {e}", describe(cmd)))?;
    if !out.status.success() {
        return Err(format!("{} failed with {}", describe(cmd), out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn describe(cmd: &Command) -> String {
    let mut parts = vec![cmd.get_program().to_string_lossy().into_owned()];
    parts.extend(cmd.get_args().map(|a| a.to_string_lossy().into_owned()));
    parts.join(" ")
}

fn copy(from: &Path, to: &Path) -> Result {
    fs::copy(from, to).map(drop).map_err(io_err(from))
}

fn copy_dir(from: &Path, to: &Path) -> Result {
    fs::create_dir_all(to).map_err(io_err(to))?;
    for entry in fs::read_dir(from).map_err(io_err(from))? {
        let entry = entry.map_err(io_err(from))?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(io_err(&entry.path()))?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            copy(&entry.path(), &target)?;
        }
    }
    Ok(())
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> String + use<> {
    let path = path.display().to_string();
    move |e| format!("{path}: {e}")
}
