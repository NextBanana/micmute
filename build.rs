//! Embeds the icon, manifest and version information into the exe.
//!
//! An exe with no icon, no manifest and no version block is a warning sign to
//! heuristic scanners. The resource block changes nothing about behaviour, but
//! it makes the file recognisable as a regular program.
//!
//! The resource compiler `rc.exe` ships with the Windows SDK and is only on
//! PATH inside the Developer Command Prompt. So that `cargo build` works from
//! an ordinary console too, it is located here when needed.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/micmute.rc");
    println!("cargo:rerun-if-changed=assets/micmute.ico");
    println!("cargo:rerun-if-changed=assets/micmute.manifest");

    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let compiled = if target.contains("msvc") {
        compile_msvc(&out_dir)
    } else {
        compile_gnu(&out_dir)
    };

    match compiled {
        Some(path) => println!("cargo:rustc-link-arg-bins={}", path.display()),
        None => println!(
            "cargo:warning=Resources were NOT embedded - the exe gets no icon, \
             no manifest and no version information. See BUILD-MSVC.md."
        ),
    }
}

/// MSVC: rc.exe or llvm-rc produces a .res file the linker consumes directly.
fn compile_msvc(out_dir: &Path) -> Option<PathBuf> {
    let rc = find_rc()?;
    let res = out_dir.join("micmute.res");
    let ok = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg("assets/micmute.rc")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok.then_some(res)
}

/// GNU: windres produces a COFF object file.
fn compile_gnu(out_dir: &Path) -> Option<PathBuf> {
    let windres = ["x86_64-w64-mingw32-windres", "windres"]
        .into_iter()
        .find(|c| exists_on_path(c))?;
    let object = out_dir.join("micmute_res.o");
    let ok = Command::new(windres)
        .args(["-I", ".", "-O", "coff", "assets/micmute.rc"])
        .arg("-o")
        .arg(&object)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok.then_some(object)
}

fn find_rc() -> Option<PathBuf> {
    // PATH first, as set up by the Developer Command Prompt.
    for candidate in ["rc.exe", "llvm-rc.exe", "llvm-rc"] {
        if exists_on_path(candidate) {
            return Some(PathBuf::from(candidate));
        }
    }

    // Otherwise look inside the Windows SDK and take the newest version.
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(program_files) = std::env::var(var) else {
            continue;
        };
        let bin = Path::new(&program_files)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        let Ok(entries) = std::fs::read_dir(&bin) else {
            continue;
        };

        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();

        for version in versions.into_iter().rev() {
            for arch in ["x64", "x86"] {
                let candidate = version.join(arch).join("rc.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn exists_on_path(program: &str) -> bool {
    Command::new(program).arg("/?").output().is_ok()
}
