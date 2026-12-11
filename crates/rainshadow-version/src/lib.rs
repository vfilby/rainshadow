//! The build's version: `MAJOR.MINOR` from the repository's `VERSION` file (bumped by hand
//! with `scripts/bump.sh`), and PATCH = the number of commits since `VERSION` last changed,
//! so every commit on main has its own number. [`GIT_HASH`] is the commit it was built from.
//!
//! CI and packagers without the full git history set `RAINSHADOW_VERSION` (X.Y.Z) and
//! `RAINSHADOW_GIT_HASH` at build time (`scripts/version.sh --hash` prints both). Without
//! git or those, the build is `MAJOR.MINOR.0 (unknown)`.

include!(concat!(env!("OUT_DIR"), "/version.rs"));

/// `X.Y.Z` → (X, Y, Z). A leading `v` and any `-pre` / `+build` suffix are ignored.
pub fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split(['-', '+']).next()?;
    let mut parts = v.split('.').map(|p| p.parse::<u64>().ok());
    let r = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(r)
}

/// Whether `candidate` is a later version than `current`. Unparseable versions never are.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_build_has_a_version() {
        assert!(parse(VERSION).is_some(), "{VERSION}");
        assert!(!GIT_HASH.is_empty());
        assert_eq!(LONG, format!("{VERSION} ({GIT_HASH})"));
    }

    #[test]
    fn parses_and_compares() {
        assert_eq!(parse("v0.2.17"), Some((0, 2, 17)));
        assert_eq!(parse("1.0.3+abc"), Some((1, 0, 3)));
        assert_eq!(parse("1.0"), None);
        assert_eq!(parse("1.0.x"), None);
        assert_eq!(parse("1.0.0.0"), None);
        assert!(is_newer("v0.2.10", "0.2.9"));
        assert!(is_newer("0.3.0", "0.2.99"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.9", "0.2.9"));
        assert!(!is_newer("0.2.8", "0.2.9"));
        assert!(!is_newer("garbage", "0.2.9"));
    }
}
