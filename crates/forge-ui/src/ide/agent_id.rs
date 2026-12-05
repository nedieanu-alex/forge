use std::path::Path;

pub fn path_hex(path: &Path, root: Option<&Path>) -> String {
    let relative = root
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    let key = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    fnv_hex(key.as_bytes())
}

pub fn fnv_hex(bytes: &[u8]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_hex_is_relative_and_sixteen_hex_digits() {
        let root = Path::new("project");
        let inside = path_hex(&root.join("src").join("lib.rs"), Some(root));
        assert_eq!(inside, path_hex(Path::new("src/lib.rs"), None));
        assert_eq!(inside.len(), 16);
        assert!(inside.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(inside, path_hex(Path::new("src/main.rs"), None));
    }

    #[test]
    fn fnv_hex_matches_the_published_vector() {
        assert_eq!(fnv_hex(b""), "cbf29ce484222325");
        assert_eq!(fnv_hex(b"a"), "af63dc4c8601ec8c");
    }
}
