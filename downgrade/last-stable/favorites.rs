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
}
