//! Works out the build's version and git hash (see `src/lib.rs`) and writes them to
//! `$OUT_DIR/version.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let version_file = root.join("VERSION");
    println!("cargo:rerun-if-changed={}", version_file.display());
    println!("cargo:rerun-if-env-changed=RAINSHADOW_VERSION");
    println!("cargo:rerun-if-env-changed=RAINSHADOW_GIT_HASH");

    let base = std::fs::read_to_string(&version_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| is_major_minor(s))
        .unwrap_or_else(|| {
            // Not in the repository (a packaged crate): the package version is the best guess.
            let v = std::env::var("CARGO_PKG_VERSION").unwrap();
            v.rsplit_once('.').map_or("0.0".into(), |(mm, _)| mm.to_string())
        });

    let from_env = std::env::var("RAINSHADOW_VERSION").ok().filter(|v| !v.is_empty());
    let env_hash = std::env::var("RAINSHADOW_GIT_HASH").ok().filter(|v| !v.is_empty());
    let (version, hash) = match from_env {
        Some(v) => (v.trim_start_matches('v').to_string(), env_hash.unwrap_or_else(|| "unknown".into())),
        None => match from_git(&root) {
            Some((patch, hash)) => (format!("{base}.{patch}"), env_hash.unwrap_or(hash)),
            None => (format!("{base}.0"), env_hash.unwrap_or_else(|| "unknown".into())),
        },
    };

    let long = format!("{version} ({hash})");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("version.rs");
    std::fs::write(
        out,
        format!(
            "/// MAJOR.MINOR.PATCH.\npub const VERSION: &str = {version:?};\n\
             /// Short git hash of the build (`unknown` when it couldn't be found).\npub const GIT_HASH: &str = {hash:?};\n\
             /// `VERSION (GIT_HASH)`, for --version and About.\npub const LONG: &str = {long:?};\n"
        ),
    )
    .unwrap();
}

fn is_major_minor(s: &str) -> bool {
    let num = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let mut parts = s.split('.');
    num(parts.next()) && num(parts.next()) && parts.next().is_none()
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// (patch, short hash): patch counts the commits since `VERSION` last changed. None outside
/// git or in a shallow clone, where the count would be wrong.
fn from_git(root: &Path) -> Option<(u64, String)> {
    if git(root, &["rev-parse", "--is-shallow-repository"])? != "false" {
        return None;
    }
    let hash = git(root, &["rev-parse", "--short=9", "HEAD"])?;
    let patch = match git(root, &["log", "-1", "--format=%H", "--", "VERSION"]) {
        Some(bump) if !bump.is_empty() => {
            git(root, &["rev-list", "--count", &format!("{bump}..HEAD")])?.parse().ok()?
        }
        _ => 0,
    };
    // Rerun when HEAD moves: HEAD itself, the branch it points at, and packed refs.
    let mut watch = vec![git(root, &["rev-parse", "--git-path", "HEAD"])?];
    if let Some(r) = git(root, &["symbolic-ref", "-q", "HEAD"]) {
        watch.extend(git(root, &["rev-parse", "--git-path", &r]));
    }
    watch.extend(git(root, &["rev-parse", "--git-path", "packed-refs"]));
    for p in watch {
        let p = if Path::new(&p).is_absolute() { PathBuf::from(p) } else { root.join(p) };
        // A path that doesn't exist would make cargo rerun this on every build.
        if p.exists() {
            println!("cargo:rerun-if-changed={}", p.display());
        }
    }
    Some((patch, hash))
}
