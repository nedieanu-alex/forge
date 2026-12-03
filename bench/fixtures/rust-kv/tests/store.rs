use rust_kv_fixture::KvStore;

#[test]
fn set_get_remove_roundtrip() {
    let mut store = KvStore::default();
    store.set("a", "1");
    assert_eq!(store.get("a"), Some("1"));
    assert!(store.remove("a"));
    assert_eq!(store.get("a"), None);
}
