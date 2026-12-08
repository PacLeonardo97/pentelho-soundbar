//! Report: dependency security gates detected vulnerable `TeamSpeak` crypto, bundled
//! SQLite, JSON and build-time ZIP dependencies, plus a yanked pin-project-lite.
//! Expected: the resolved backend graph contains patched upstream releases.
//! Reproduction: inspect the checked-in lockfile; functional protocol/database
//! tests independently protect behavior while private adapters migrate.
fn versions(name: &str) -> Vec<(u64, u64, u64)> {
    include_str!("../../Cargo.lock")
        .split("[[package]]")
        .filter(|package| {
            package
                .lines()
                .any(|line| line == format!("name = \"{name}\""))
        })
        .map(|package| {
            let version = package
                .lines()
                .find_map(|line| line.strip_prefix("version = \""))
                .unwrap();
            let parts: Vec<_> = version
                .trim_end_matches('"')
                .split('.')
                .map(|p| p.parse::<u64>().unwrap())
                .collect();
            (parts[0], parts[1], parts[2])
        })
        .collect()
}
#[test]
fn backend_dependencies_resolve_patched_releases() {
    for (name, minimum) in [
        ("crypto-bigint", (0, 7, 9)),
        ("curve25519-dalek", (5, 1, 0)),
        ("libsqlite3-sys", (0, 39, 0)),
        ("serde_json", (1, 0, 157)),
        ("zip", (9, 0, 5)),
        ("pin-project-lite", (0, 2, 19)),
    ] {
        let resolved = versions(name);
        assert!(!resolved.is_empty(), "expected {name} in backend graph");
        assert!(
            resolved.iter().all(|version| *version >= minimum),
            "{name} must resolve at least {minimum:?}, got {resolved:?}"
        );
    }
}
