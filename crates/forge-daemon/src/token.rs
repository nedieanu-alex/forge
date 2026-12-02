//! The shared secret that every client must present first.

use std::fmt;
use std::io::{ErrorKind, Write};

use forge_paths::DataDir;

use crate::DaemonError;

const TOKEN_BYTES: usize = 32;

/// 32 random bytes as 64 lowercase hex characters. Never logged; `Debug` redacts it.
#[derive(Clone)]
pub struct Token(String);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

impl Token {
    /// Read `<data>/ipc/token`, creating it if it is missing or malformed.
    pub fn load_or_create(data: &DataDir) -> Result<Self, DaemonError> {
        data.ipc_dir()?;
        match Self::load(data) {
            Ok(token) => Ok(token),
            Err(DaemonError::Io(err)) if err.kind() == ErrorKind::NotFound => Self::create(data),
            Err(DaemonError::Token(_)) => Self::create(data),
            Err(err) => Err(err),
        }
    }

    /// Read the existing token; `Io(NotFound)` when no daemon ever ran here.
    pub fn load(data: &DataDir) -> Result<Self, DaemonError> {
        let text = std::fs::read_to_string(data.token_path())?;
        let text = text.trim();
        if text.len() == TOKEN_BYTES * 2 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(Self(text.to_ascii_lowercase()))
        } else {
            Err(DaemonError::Token("token file is malformed".into()))
        }
    }

    fn create(data: &DataDir) -> Result<Self, DaemonError> {
        let mut bytes = [0u8; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(|err| DaemonError::Token(err.to_string()))?;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let path = data.token_path();
        let tmp = path.with_extension("tmp");
        {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp)?;
            file.write_all(hex.as_bytes())?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, &path)?;
        Ok(Self(hex))
    }

    /// Constant-time comparison with a token a client sent.
    pub fn matches(&self, other: &str) -> bool {
        let a = self.0.as_bytes();
        let b = other.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }

    /// The secret text, for the client's `Hello`. Do not log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn data(name: &str) -> DataDir {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/unit-tmp")
            .join(format!("token-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        DataDir::from_flag(&root).unwrap()
    }

    #[test]
    fn token_is_64_hex_and_stable_across_loads() {
        let data = data("stable");
        let first = Token::load_or_create(&data).unwrap();
        assert_eq!(first.expose().len(), 64);
        assert!(first.expose().bytes().all(|b| b.is_ascii_hexdigit()));
        let second = Token::load_or_create(&data).unwrap();
        assert_eq!(first.expose(), second.expose());
        assert_eq!(Token::load(&data).unwrap().expose(), first.expose());
    }

    #[test]
    fn debug_never_shows_the_secret() {
        let data = data("debug");
        let token = Token::load_or_create(&data).unwrap();
        let shown = format!("{token:?}");
        assert!(!shown.contains(token.expose()));
        assert_eq!(shown, "Token(***)");
    }

    #[test]
    fn matches_only_the_exact_token() {
        let data = data("matches");
        let token = Token::load_or_create(&data).unwrap();
        assert!(token.matches(token.expose()));
        assert!(!token.matches(""));
        assert!(!token.matches(&"0".repeat(64)));
    }

    #[test]
    fn malformed_file_is_replaced() {
        let data = data("malformed");
        data.ipc_dir().unwrap();
        std::fs::write(data.token_path(), "nope").unwrap();
        assert!(matches!(Token::load(&data), Err(DaemonError::Token(_))));
        let token = Token::load_or_create(&data).unwrap();
        assert_eq!(token.expose().len(), 64);
    }

    #[test]
    fn missing_file_is_not_found() {
        let data = data("missing");
        match Token::load(&data) {
            Err(DaemonError::Io(err)) => assert_eq!(err.kind(), ErrorKind::NotFound),
            other => panic!("unexpected {other:?}"),
        }
    }
}
