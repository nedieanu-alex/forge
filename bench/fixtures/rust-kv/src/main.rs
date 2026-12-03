fn main() {
    let mut store = rust_kv_fixture::KvStore::default();
    store.set("hello", "world");
    println!("{}", store.get("hello").unwrap_or("missing"));
}
