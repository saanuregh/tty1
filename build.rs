// Bundles the frontend with Bun into OUT_DIR, where `src/render/mod.rs`
// embeds it. Bun's version is pinned in `mise.lock`; `mise install` provides it.
use std::env;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, exit};

const ENTRIES: [&str; 2] = ["dashboard", "settings"];
const JS_FLAGS: [&str; 3] = ["--target=browser", "--format=iife", "--minify"];
const CSS_FLAGS: [&str; 1] = ["--minify"];

fn main() {
    println!("cargo::rerun-if-changed=src/static/js");
    println!("cargo::rerun-if-changed=src/static/css");
    println!("cargo::rerun-if-changed=tsconfig.json");
    println!("cargo::rerun-if-env-changed=BUN");

    let bun = env::var_os("BUN").unwrap_or_else(|| OsString::from("bun"));
    let out_dir = env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR for build scripts");
    let out_dir = Path::new(&out_dir);

    for name in ENTRIES {
        bundle(
            &bun,
            &format!("src/static/js/{name}.ts"),
            &JS_FLAGS,
            &out_dir.join(format!("{name}.bundle.js")),
        );
        bundle(
            &bun,
            &format!("src/static/css/{name}.css"),
            &CSS_FLAGS,
            &out_dir.join(format!("{name}.bundle.css")),
        );
    }
}

fn bundle(bun: &OsStr, entry: &str, flags: &[&str], outfile: &Path) {
    let status = Command::new(bun)
        .arg("build")
        .arg(entry)
        .args(flags)
        .arg("--outfile")
        .arg(outfile)
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => fail(&format!(
            "bun build {entry} failed ({status}); see Bun's error in the build script output."
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => fail(&format!(
            "Bun not found ({}). Run \"mise install\", or set BUN to the bun binary.",
            match env::var_os("BUN") {
                Some(path) => format!("BUN={}", path.to_string_lossy()),
                None => "BUN unset, nothing named \"bun\" on PATH".to_string(),
            }
        )),
        Err(error) => fail(&format!("could not run bun build {entry}: {error}")),
    }
}

fn fail(message: &str) -> ! {
    println!("cargo::error={message}");
    exit(1);
}
