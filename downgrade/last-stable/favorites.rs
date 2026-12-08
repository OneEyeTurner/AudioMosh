// Runs inside the last stable release's favorites.rs (downgrade/check.sh).
use super::*;
include!(concat!(env!("MOSH_DOWNGRADE_DIR"), "/last-stable/kept.rs"));

#[test]
fn last_stable_reads_favorites_json() {
    let dir = copied("favorites.json");
    let path = dir.join("favorites.json");
    let store = Favorites::load(Some(path.clone()), 1_800_000_000);
    assert_eq!(store.take_notice(), None, "it kept the file aside");
    assert!(path.exists(), "it moved the file aside");
    let list = store.list();
    assert_kept("favorites.json", &serde_json::to_value(File { favorites: &list }).unwrap());
    // assert_kept cannot see a dropped link: a favorite without one writes no `url` field.
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture("favorites.json")).unwrap()).unwrap();
    let links: Vec<Option<&str>> = file["favorites"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["url"].as_str())
        .collect();
    let kept: Vec<Option<&str>> = list.iter().map(|f| f.url.as_deref()).collect();
    assert_eq!(kept, links, "it lost a favorite's link");
}
