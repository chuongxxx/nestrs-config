//! Public types ported from upstream `lib/types/*`.
//!
//! TypeScript-only helpers such as conditional types, symbol keys, and path
//! inference are represented as runtime Rust aliases or helper traits. No
//! decorator/reflection metadata is used.

use indexmap::IndexMap;
use serde_json::Value;
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// Rust equivalent of upstream `ConfigObject = Record<string, any>`.
pub type ConfigObject = IndexMap<String, Value>;

/// String/symbol-equivalent key accepted by upstream APIs such as
/// `registerAs(token, ...)` and `ConfigService#get(propertyPath)`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ConfigKey {
    String(String),
    Symbol(SymbolKey),
}

impl ConfigKey {
    /// Creates a string key accepted by upstream string-token APIs.
    pub fn string(value: impl Into<String>) -> Self {
        Self::String(value.into())
    }

    /// Creates a symbol-like key for upstream `symbol` token parity.
    pub fn symbol(description: impl Into<String>) -> Self {
        Self::Symbol(SymbolKey::new(description))
    }

    /// Mirrors JavaScript's `token.toString()` behavior used by upstream
    /// `getConfigToken`.
    pub fn token_text(&self) -> String {
        match self {
            Self::String(value) => value.clone(),
            Self::Symbol(symbol) => symbol.to_string(),
        }
    }

    /// Returns true when this key came from an upstream string token.
    pub fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    /// Returns true when this key came from an upstream symbol token.
    pub fn is_symbol(&self) -> bool {
        matches!(self, Self::Symbol(_))
    }
}

impl fmt::Display for ConfigKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.token_text())
    }
}

impl From<String> for ConfigKey {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for ConfigKey {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

impl From<&String> for ConfigKey {
    fn from(value: &String) -> Self {
        Self::String(value.clone())
    }
}

impl From<SymbolKey> for ConfigKey {
    fn from(value: SymbolKey) -> Self {
        Self::Symbol(value)
    }
}

impl From<&SymbolKey> for ConfigKey {
    fn from(value: &SymbolKey) -> Self {
        Self::Symbol(value.clone())
    }
}

/// Rust stand-in for a JavaScript `symbol` token.
///
/// Symbols with the same description are intentionally distinct, matching
/// JavaScript's `Symbol("name") !== Symbol("name")`; their display text still
/// follows `Symbol(name)` for provider token generation parity.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SymbolKey {
    description: String,
    identity: u64,
}

impl SymbolKey {
    /// Creates a distinct Rust stand-in for JavaScript `Symbol(description)`.
    pub fn new(description: impl Into<String>) -> Self {
        static NEXT_SYMBOL_ID: AtomicU64 = AtomicU64::new(1);

        Self {
            description: description.into(),
            identity: NEXT_SYMBOL_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Returns the symbol description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Returns the generated identity used to keep equal descriptions distinct.
    pub fn identity(&self) -> u64 {
        self.identity
    }
}

impl fmt::Display for SymbolKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.description.is_empty() {
            f.write_str("Symbol()")
        } else {
            write!(f, "Symbol({})", self.description)
        }
    }
}

/// Provider token string generated for a string or symbol-equivalent key.
pub fn config_token(key: impl Into<ConfigKey>) -> String {
    format!("CONFIGURATION({})", key.into().token_text())
}

/// Return value produced by a synchronous config factory.
///
/// Upstream also allows `Promise<T>`. Async factories should be represented by
/// the module layer that awaits them before yielding this object.
pub type ConfigFactoryReturnValue = ConfigObject;

/// Rust equivalent of upstream `ConfigType<T>`.
///
/// TypeScript unwraps a factory return type, including promises. Rust callers can
/// use this alias when the concrete factory output type is already known.
pub type ConfigType<T> = T;

/// Rust has no direct equivalent for TypeScript's `NoInferType<T>` helper.
/// Keeping this alias makes the upstream concept traceable in public APIs.
pub type NoInferType<T> = T;

/// Function used to parse raw environment file bytes into a config object.
pub type Parser = Arc<dyn Fn(&[u8]) -> ConfigObject + Send + Sync + 'static>;

/// Runtime representation of upstream dotted `Path<T>` string literal types.
pub type Path = String;

/// Runtime value returned for a dotted path lookup.
pub type PathValue = Value;

/// Helper behavior for dotted paths over `ConfigObject`.
pub trait PathValueExt {
    /// Returns the value at `path`, where `.` separates nested object keys.
    fn path_value(&self, path: &str) -> Option<&Value>;

    /// Returns a top-level string key or dotted path value. Symbol keys are
    /// intentionally not projected into `ConfigObject` string storage.
    fn key_value(&self, key: &ConfigKey) -> Option<&Value> {
        match key {
            ConfigKey::String(path) => self.path_value(path),
            ConfigKey::Symbol(_) => None,
        }
    }

    /// Returns true if `path` resolves to a value.
    fn contains_path(&self, path: &str) -> bool {
        self.path_value(path).is_some()
    }

    /// Returns true if a string or symbol-equivalent key resolves to a value.
    fn contains_key(&self, key: &ConfigKey) -> bool {
        self.key_value(key).is_some()
    }
}

impl PathValueExt for ConfigObject {
    fn path_value(&self, path: &str) -> Option<&Value> {
        if path.is_empty() {
            return None;
        }

        let mut parts = path.split('.');
        let first = parts.next()?;
        let mut current = self.get(first)?;

        for part in parts {
            match current {
                Value::Object(object) => current = object.get(part)?,
                _ => return None,
            }
        }

        Some(current)
    }
}

/// Creates an empty config object.
pub fn config_object() -> ConfigObject {
    ConfigObject::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn config_object_is_indexed_by_string_keys() {
        let mut object = config_object();
        object.insert("port".to_string(), json!(3000));

        assert_eq!(object.get("port"), Some(&json!(3000)));
    }

    #[test]
    fn path_value_reads_nested_objects() {
        let mut object = config_object();
        object.insert(
            "database".to_string(),
            json!({
                "host": "localhost",
                "pool": { "max": 10 }
            }),
        );

        assert_eq!(
            object.path_value("database.host"),
            Some(&json!("localhost"))
        );
        assert_eq!(object.path_value("database.pool.max"), Some(&json!(10)));
        assert!(object.contains_path("database.pool.max"));
        assert!(!object.contains_path("database.pool.min"));
    }

    #[test]
    fn config_key_preserves_string_and_symbol_token_text() {
        let string_key = ConfigKey::from("database");
        let symbol_key = ConfigKey::symbol("database");

        assert!(string_key.is_string());
        assert!(symbol_key.is_symbol());
        assert_eq!(config_token(string_key), "CONFIGURATION(database)");
        assert_eq!(config_token(symbol_key), "CONFIGURATION(Symbol(database))");
    }

    #[test]
    fn symbol_keys_with_same_description_are_distinct() {
        let first = SymbolKey::new("database");
        let second = SymbolKey::new("database");

        assert_ne!(first, second);
        assert_eq!(first.to_string(), "Symbol(database)");
        assert_eq!(second.to_string(), "Symbol(database)");
    }

    #[test]
    fn key_value_supports_string_paths_but_not_symbols() {
        let mut object = config_object();
        object.insert("database".to_string(), json!({ "host": "localhost" }));

        assert_eq!(
            object.key_value(&ConfigKey::from("database.host")),
            Some(&json!("localhost"))
        );
        assert_eq!(object.key_value(&ConfigKey::symbol("database")), None);
    }
}
