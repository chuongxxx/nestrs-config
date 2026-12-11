//! Utilities ported from `@nestjs/config/lib/utils`.
//!
//! TypeScript's provider metadata and callable object properties do not map
//! directly to Rust, so the registration helpers expose small descriptor types
//! that `ConfigModule` can later translate into its provider model.
//!
//! Upstream `registerAs()` mutates function metadata and exposes `asProvider`
//! for Nest runtime DI. Rust stores the same source concepts in explicit
//! descriptors instead of decorators, reflection metadata, or runtime injection.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Display};
use std::io::Cursor;

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::settings::types::ConfigKey;

/// Upstream `PARTIAL_CONFIGURATION_KEY`.
pub const PARTIAL_CONFIGURATION_KEY: &str = "PARTIAL_CONFIGURATION_KEY";

/// Upstream `PARTIAL_CONFIGURATION_PROPNAME`.
pub const PARTIAL_CONFIGURATION_PROPNAME: &str = "KEY";

/// Upstream `AS_PROVIDER_METHOD_KEY`.
pub const AS_PROVIDER_METHOD_KEY: &str = "asProvider";

/// Parsed dotenv key/value pairs.
pub type EnvMap = IndexMap<String, String>;

/// Parser signature matching the upstream `Parser` concept.
pub type Parser = fn(&[u8]) -> Result<EnvMap, dotenvy::Error>;

/// Provider descriptor returned by [`create_config_provider`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigProviderDescriptor {
    pub provide: String,
    pub inject: Vec<String>,
}

/// Descriptor matching the useful part of upstream `asProvider()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigAsProviderDescriptor {
    pub imports_feature_token: String,
    pub inject: Vec<String>,
}

/// Rust representation of a `registerAs()` config factory.
#[derive(Clone)]
pub struct RegisteredConfigFactory<F> {
    key: ConfigKey,
    key_text: String,
    config_token: String,
    factory: F,
}

impl<F> RegisteredConfigFactory<F> {
    /// Returns the generated registration token text.
    pub fn key(&self) -> &str {
        &self.key_text
    }

    /// Returns the original string or symbol-equivalent registration key.
    pub fn registration_key(&self) -> &ConfigKey {
        &self.key
    }

    /// Returns the upstream `getConfigToken()` provider token.
    pub fn config_token(&self) -> &str {
        &self.config_token
    }

    /// Borrows the wrapped Rust config factory.
    pub fn factory(&self) -> &F {
        &self.factory
    }

    /// Consumes the registration and returns the wrapped factory.
    pub fn into_factory(self) -> F {
        self.factory
    }

    /// Returns the Rust descriptor for upstream `registerAs(...).asProvider()`.
    pub fn as_provider(&self) -> ConfigAsProviderDescriptor {
        ConfigAsProviderDescriptor {
            imports_feature_token: self.config_token.clone(),
            inject: vec![self.config_token.clone()],
        }
    }
}

/// Formats the Nest configuration injection token.
pub fn get_config_token(token: impl Into<ConfigKey>) -> String {
    format!("CONFIGURATION({})", token.into().token_text())
}

/// Creates a provider descriptor for an unregistered factory.
///
/// Upstream falls back to `randomUUID()` when no `KEY` metadata exists. The
/// Rust utility accepts that fallback token from the caller so the module layer
/// can choose a deterministic test token or a UUID crate later.
pub fn create_config_provider(token: impl Into<ConfigKey>) -> ConfigProviderDescriptor {
    ConfigProviderDescriptor {
        provide: get_config_token(token),
        inject: Vec::new(),
    }
}

/// Creates a provider descriptor, preferring upstream-style `KEY` metadata
/// when a registered factory already supplied one.
pub fn create_config_provider_with_metadata(
    factory_key_metadata: Option<&str>,
    fallback_token: impl Into<ConfigKey>,
) -> ConfigProviderDescriptor {
    ConfigProviderDescriptor {
        provide: factory_key_metadata
            .map(str::to_owned)
            .unwrap_or_else(|| get_config_token(fallback_token)),
        inject: Vec::new(),
    }
}

/// Creates a provider descriptor for a [`register_as`] factory.
pub fn create_registered_config_provider<F>(
    factory: &RegisteredConfigFactory<F>,
) -> ConfigProviderDescriptor {
    ConfigProviderDescriptor {
        provide: factory.config_token.clone(),
        inject: Vec::new(),
    }
}

/// Returns registration metadata from a registered factory.
pub fn get_registration_token<F>(factory: &RegisteredConfigFactory<F>) -> &str {
    factory.key()
}

/// Returns the original string/symbol-equivalent registration key.
pub fn get_registration_key<F>(factory: &RegisteredConfigFactory<F>) -> &ConfigKey {
    factory.registration_key()
}

/// Returns the default dotenv parser.
pub fn get_default_parser() -> Parser {
    parse_dotenv
}

/// Parses dotenv bytes using `dotenvy`.
pub fn parse_dotenv(bytes: &[u8]) -> Result<EnvMap, dotenvy::Error> {
    let mut parsed = EnvMap::new();
    for item in dotenvy::from_read_iter(Cursor::new(bytes)) {
        let (key, value) = item?;
        parsed.insert(key, value);
    }
    Ok(parsed)
}

/// Shallow-merges a partial config into a host object.
///
/// With a token, this mirrors upstream `set(host, token, partial)` and returns
/// the inserted partial. Without a token, this mirrors `Object.assign(host,
/// partial)` for JSON objects.
pub fn merge_config_object(host: &mut Value, partial: Value, token: Option<&str>) -> Option<Value> {
    if let Some(token) = token {
        set_path(host, token, partial.clone());
        return Some(partial);
    }

    let Value::Object(partial_object) = partial else {
        return None;
    };

    ensure_object(host);
    let host_object = host.as_object_mut().expect("host was just made object");
    for (key, value) in partial_object {
        host_object.insert(key, value);
    }
    None
}

/// Registers a config factory behind a token.
pub fn register_as<F>(token: impl Into<ConfigKey>, factory: F) -> RegisteredConfigFactory<F> {
    let key = token.into();
    let key_text = key.token_text();
    let config_token = get_config_token(key.clone());
    RegisteredConfigFactory {
        key,
        key_text,
        config_token,
        factory,
    }
}

/// Returns a value at a dotted path.
pub fn get_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = value;
    for segment in path_segments(path) {
        current = match current {
            Value::Object(object) => object.get(segment)?,
            Value::Array(values) => values.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// Returns true when a dotted path exists, including when the value is null.
pub fn has_path(value: &Value, path: &str) -> bool {
    get_path(value, path).is_some()
}

/// Sets a value at a dotted path, creating nested objects as needed.
pub fn set_path(host: &mut Value, path: &str, value: Value) {
    let segments = path_segments(path).collect::<Vec<_>>();
    if segments.is_empty() {
        *host = value;
        return;
    }

    let mut current = host;

    for (index, segment) in segments[..segments.len().saturating_sub(1)]
        .iter()
        .enumerate()
    {
        let next_is_index = segments
            .get(index + 1)
            .is_some_and(|next| path_index(next).is_some());
        current = ensure_child(current, segment, next_is_index);
    }

    set_child(current, segments[segments.len() - 1], value);
}

/// Options for dotenv-style variable expansion.
#[derive(Clone, Debug, Default)]
pub struct ExpandOptions {
    /// Variables visible as `process.env` to expansion. When omitted, the real
    /// process environment is used.
    pub process_env: Option<HashMap<String, String>>,
}

/// Errors produced by variable expansion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandError {
    RecursiveReference(String),
}

impl Display for ExpandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RecursiveReference(key) => {
                write!(f, "recursive dotenv variable reference involving {key}")
            }
        }
    }
}

impl std::error::Error for ExpandError {}

/// Expands `$VAR` and `${VAR}` references in parsed dotenv values.
pub fn expand_variables(parsed: &EnvMap) -> Result<EnvMap, ExpandError> {
    expand_variables_with_options(parsed, ExpandOptions::default())
}

/// Expands variables with explicit options.
pub fn expand_variables_with_options(
    parsed: &EnvMap,
    options: ExpandOptions,
) -> Result<EnvMap, ExpandError> {
    let process_env = options
        .process_env
        .unwrap_or_else(|| std::env::vars().collect::<HashMap<_, _>>());

    let mut expanded = EnvMap::new();
    for key in parsed.keys() {
        expand_key(
            key,
            parsed,
            &process_env,
            &mut expanded,
            &mut HashSet::new(),
        )?;
    }
    Ok(expanded)
}

fn expand_key(
    key: &str,
    parsed: &EnvMap,
    process_env: &HashMap<String, String>,
    expanded: &mut EnvMap,
    resolving: &mut HashSet<String>,
) -> Result<String, ExpandError> {
    if let Some(value) = expanded.get(key) {
        return Ok(value.clone());
    }

    let Some(raw) = parsed.get(key) else {
        return Ok(String::new());
    };

    if let Some(value) = process_env_override(key, raw, process_env) {
        expanded.insert(key.to_owned(), value.clone());
        return Ok(value.clone());
    }

    if !resolving.insert(key.to_owned()) {
        return Ok(String::new());
    }

    let value = expand_value(raw, parsed, process_env, expanded, resolving)?;
    resolving.remove(key);
    expanded.insert(key.to_owned(), value.clone());
    Ok(value)
}

fn expand_value(
    raw: &str,
    parsed: &EnvMap,
    process_env: &HashMap<String, String>,
    expanded: &mut EnvMap,
    resolving: &mut HashSet<String>,
) -> Result<String, ExpandError> {
    let mut result = raw.to_owned();
    let mut seen = HashSet::new();

    while let Some(reference) = find_next_reference(&result) {
        seen.insert(result.clone());

        let (key, splitter, rest) = split_expression(&reference.expression);
        let value = resolve_reference_value(key, parsed, process_env, expanded, resolving)?;
        let has_value = value.as_deref().is_some_and(|value| !value.is_empty());

        let replacement = match splitter {
            Some(":+") | Some("+") => {
                if has_value {
                    rest.to_owned()
                } else {
                    String::new()
                }
            }
            _ => {
                if let Some(value) = value.filter(|value| !value.is_empty()) {
                    if seen.contains(value.as_str()) {
                        rest.to_owned()
                    } else {
                        value
                    }
                } else {
                    rest.to_owned()
                }
            }
        };

        result.replace_range(reference.start..reference.end, &replacement);
        if expanded.get(key) == Some(&result) {
            break;
        }
    }

    Ok(resolve_escape_sequences(&result))
}

fn resolve_reference_value(
    key: &str,
    parsed: &EnvMap,
    process_env: &HashMap<String, String>,
    expanded: &mut EnvMap,
    resolving: &mut HashSet<String>,
) -> Result<Option<String>, ExpandError> {
    if let Some(raw) = parsed.get(key) {
        if let Some(value) = process_env_override(key, raw, process_env) {
            return Ok(Some(value.clone()));
        }
        return expand_key(key, parsed, process_env, expanded, resolving).map(Some);
    }

    Ok(process_env
        .get(key)
        .filter(|value| !value.is_empty())
        .cloned())
}

fn process_env_override<'a>(
    key: &str,
    parsed_value: &str,
    process_env: &'a HashMap<String, String>,
) -> Option<&'a String> {
    process_env
        .get(key)
        .filter(|value| !value.is_empty() && *value != parsed_value)
}

#[derive(Debug, PartialEq, Eq)]
struct VariableReference {
    start: usize,
    end: usize,
    expression: String,
}

fn find_next_reference(value: &str) -> Option<VariableReference> {
    let chars = value.char_indices().collect::<Vec<_>>();
    let mut index = 0;

    while let Some((start, ch)) = chars.get(index).copied() {
        if ch != '$' || is_escaped_dollar(value, start) {
            index += 1;
            continue;
        }

        let (_, next) = chars.get(index + 1).copied()?;

        if next == '{' {
            let expression_start = chars.get(index + 2).map_or(value.len(), |(pos, _)| *pos);
            for end_index in index + 2..chars.len() {
                let (end, end_ch) = chars[end_index];
                if end_ch == '{' {
                    break;
                }
                if end_ch == '}' {
                    if end == expression_start {
                        break;
                    }
                    let expression = value[expression_start..end].to_owned();
                    let close_end = chars
                        .get(end_index + 1)
                        .map_or(value.len(), |(pos, _)| *pos);
                    return Some(VariableReference {
                        start,
                        end: close_end,
                        expression,
                    });
                }
            }
        } else if is_plain_variable_start(next) {
            let expression_start = chars[index + 1].0;
            let mut end_index = index + 2;
            while chars
                .get(end_index)
                .is_some_and(|(_, ch)| is_plain_variable_continue(*ch))
            {
                end_index += 1;
            }
            let end = chars.get(end_index).map_or(value.len(), |(pos, _)| *pos);
            return Some(VariableReference {
                start,
                end,
                expression: value[expression_start..end].to_owned(),
            });
        }

        index += 1;
    }

    None
}

fn split_expression(expression: &str) -> (&str, Option<&'static str>, &str) {
    let splitters = [":+", "+", ":-", "-"];
    let Some((index, splitter)) = expression
        .char_indices()
        .filter_map(|(index, _)| {
            splitters
                .iter()
                .copied()
                .find(|splitter| expression[index..].starts_with(splitter))
                .map(|splitter| (index, splitter))
        })
        .next()
    else {
        return (expression, None, "");
    };

    (
        &expression[..index],
        Some(splitter),
        &expression[index + splitter.len()..],
    )
}

fn is_escaped_dollar(value: &str, dollar_index: usize) -> bool {
    value[..dollar_index]
        .chars()
        .rev()
        .take_while(|ch| *ch == '\\')
        .count()
        % 2
        == 1
}

fn is_plain_variable_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_plain_variable_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn resolve_escape_sequences(value: &str) -> String {
    value.replace(r"\$", "$")
}

fn ensure_object(value: &mut Value) {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
}

fn path_segments(path: &str) -> impl Iterator<Item = &str> {
    path.split('.')
}

fn path_index(segment: &str) -> Option<usize> {
    if segment.is_empty() {
        return None;
    }
    segment.parse::<usize>().ok()
}

fn ensure_child<'a>(current: &'a mut Value, segment: &str, next_is_index: bool) -> &'a mut Value {
    match current {
        Value::Array(values) => {
            let index = path_index(segment).unwrap_or(0);
            while values.len() <= index {
                values.push(Value::Null);
            }
            if !values[index].is_object() && !values[index].is_array() {
                values[index] = if next_is_index {
                    Value::Array(Vec::new())
                } else {
                    Value::Object(Map::new())
                };
            }
            &mut values[index]
        }
        _ => {
            ensure_object(current);
            let object = current
                .as_object_mut()
                .expect("current value was just made object");
            object.entry(segment.to_owned()).or_insert_with(|| {
                if next_is_index {
                    Value::Array(Vec::new())
                } else {
                    Value::Object(Map::new())
                }
            })
        }
    }
}

fn set_child(current: &mut Value, segment: &str, value: Value) {
    if let (Some(values), Some(index)) = (current.as_array_mut(), path_index(segment)) {
        while values.len() <= index {
            values.push(Value::Null);
        }
        values[index] = value;
        return;
    }

    ensure_object(current);
    current
        .as_object_mut()
        .expect("current value was just made object")
        .insert(segment.to_owned(), value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn path_get_has_and_set_traverse_nested_objects() {
        let mut value = json!({
            "database": {
                "host": "localhost",
                "port": null
            }
        });

        assert_eq!(get_path(&value, "database.host"), Some(&json!("localhost")));
        assert!(has_path(&value, "database.port"));
        assert!(!has_path(&value, "database.missing"));

        set_path(&mut value, "database.credentials.user", json!("root"));
        assert_eq!(
            get_path(&value, "database.credentials.user"),
            Some(&json!("root"))
        );
    }

    #[test]
    fn path_set_creates_objects_and_replaces_non_objects() {
        let mut value = json!({"feature": false});

        set_path(&mut value, "feature.flags.enabled", json!(true));

        assert_eq!(
            get_path(&value, "feature.flags.enabled"),
            Some(&json!(true))
        );
    }

    #[test]
    fn path_helpers_preserve_empty_segments_and_empty_path_key() {
        let mut value = json!({});

        set_path(&mut value, "", json!("empty"));
        set_path(&mut value, "database..host", json!("localhost"));

        assert_eq!(get_path(&value, ""), Some(&json!("empty")));
        assert_eq!(
            get_path(&value, "database..host"),
            Some(&json!("localhost"))
        );
        assert_eq!(get_path(&value, "database.host"), None);
    }

    #[test]
    fn path_helpers_traverse_and_create_arrays_by_numeric_segments() {
        let mut value = json!({});

        set_path(&mut value, "items.0.name", json!("first"));
        set_path(&mut value, "items.1.name", json!("second"));

        assert_eq!(get_path(&value, "items.0.name"), Some(&json!("first")));
        assert_eq!(get_path(&value, "items.1.name"), Some(&json!("second")));
        assert_eq!(get_path(&value, "items.2.name"), None);
    }

    #[test]
    fn merge_config_object_assigns_or_sets_by_token() {
        let mut host = json!({"port": 3000, "database": {"host": "old"}});

        let assigned = merge_config_object(&mut host, json!({"port": 4000}), None);
        assert_eq!(assigned, None);
        assert_eq!(get_path(&host, "port"), Some(&json!(4000)));

        let partial = json!({"host": "localhost"});
        let returned = merge_config_object(&mut host, partial.clone(), Some("database.driver"));
        assert_eq!(returned, Some(partial));
        assert_eq!(
            get_path(&host, "database.driver.host"),
            Some(&json!("localhost"))
        );
    }

    #[test]
    fn default_parser_uses_dotenvy() {
        let parser = get_default_parser();
        let parsed = parser(b"PORT=4000\nURL=myapp.test\n").expect("dotenv parses");

        assert_eq!(parsed.get("PORT"), Some(&"4000".to_owned()));
        assert_eq!(parsed.get("URL"), Some(&"myapp.test".to_owned()));
    }

    #[test]
    fn expand_variables_uses_parsed_values() {
        let parsed = EnvMap::from([
            ("URL".to_owned(), "myapp.test".to_owned()),
            ("EMAIL".to_owned(), "support@${URL}".to_owned()),
            ("ROOT".to_owned(), "https://$URL".to_owned()),
            ("NESTED".to_owned(), "$ROOT/api".to_owned()),
        ]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(HashMap::new()),
            },
        )
        .expect("expands");

        assert_eq!(
            expanded.get("EMAIL"),
            Some(&"support@myapp.test".to_owned())
        );
        assert_eq!(expanded.get("ROOT"), Some(&"https://myapp.test".to_owned()));
        assert_eq!(
            expanded.get("NESTED"),
            Some(&"https://myapp.test/api".to_owned())
        );
    }

    #[test]
    fn expand_variables_resolves_parsed_references_without_map_order_dependency() {
        let parsed = EnvMap::from([
            ("BEFORE".to_owned(), "$AFTER".to_owned()),
            ("AFTER".to_owned(), "later.test".to_owned()),
            ("PLAIN_BAD".to_owned(), "$1_AFTER".to_owned()),
        ]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(HashMap::new()),
            },
        )
        .expect("expands");

        assert_eq!(expanded.get("BEFORE"), Some(&"later.test".to_owned()));
        assert_eq!(expanded.get("AFTER"), Some(&"later.test".to_owned()));
        assert_eq!(expanded.get("PLAIN_BAD"), Some(&"$1_AFTER".to_owned()));
    }

    #[test]
    fn expand_variables_can_prefer_process_env() {
        let parsed = EnvMap::from([
            ("URL".to_owned(), "myapp.test".to_owned()),
            ("EMAIL".to_owned(), "support@${URL}".to_owned()),
        ]);
        let process_env = HashMap::from([("URL".to_owned(), "process-app.test".to_owned())]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(process_env),
            },
        )
        .expect("expands");

        assert_eq!(
            expanded.get("EMAIL"),
            Some(&"support@process-app.test".to_owned())
        );
    }

    #[test]
    fn expand_variables_keeps_escaped_references_literal() {
        let parsed = EnvMap::from([("VALUE".to_owned(), r"\${URL} and \$URL".to_owned())]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(HashMap::new()),
            },
        )
        .expect("expands");

        assert_eq!(expanded.get("VALUE"), Some(&"${URL} and $URL".to_owned()));
    }

    #[test]
    fn expand_variables_missing_references_become_empty() {
        let parsed = EnvMap::from([(
            "VALUE".to_owned(),
            "before:${MISSING}:after:$NOPE".to_owned(),
        )]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(HashMap::new()),
            },
        )
        .expect("expands");

        assert_eq!(expanded.get("VALUE"), Some(&"before::after:".to_owned()));
    }

    #[test]
    fn expand_variables_supports_dotenv_expand_default_and_alternate_operators() {
        let parsed = EnvMap::from([
            ("FIRST".to_owned(), "yes".to_owned()),
            (
                "DEFAULT_BRACED".to_owned(),
                "${MISSING:-fallback}".to_owned(),
            ),
            ("DEFAULT_SHORT".to_owned(), "${MISSING-fallback}".to_owned()),
            (
                "PRESENT_DEFAULT".to_owned(),
                "${FIRST:-fallback}".to_owned(),
            ),
            ("PRESENT_ALT".to_owned(), "${FIRST:+alternate}".to_owned()),
            (
                "PRESENT_ALT_SHORT".to_owned(),
                "${FIRST+alternate}".to_owned(),
            ),
            ("EMPTY".to_owned(), "".to_owned()),
            ("EMPTY_DEFAULT".to_owned(), "${EMPTY:-fallback}".to_owned()),
            ("EMPTY_ALT".to_owned(), "${EMPTY:+alternate}".to_owned()),
        ]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(HashMap::new()),
            },
        )
        .expect("expands");

        assert_eq!(expanded.get("DEFAULT_BRACED"), Some(&"fallback".to_owned()));
        assert_eq!(expanded.get("DEFAULT_SHORT"), Some(&"fallback".to_owned()));
        assert_eq!(expanded.get("PRESENT_DEFAULT"), Some(&"yes".to_owned()));
        assert_eq!(expanded.get("PRESENT_ALT"), Some(&"alternate".to_owned()));
        assert_eq!(
            expanded.get("PRESENT_ALT_SHORT"),
            Some(&"alternate".to_owned())
        );
        assert_eq!(expanded.get("EMPTY_DEFAULT"), Some(&"fallback".to_owned()));
        assert_eq!(expanded.get("EMPTY_ALT"), Some(&"".to_owned()));
    }

    #[test]
    fn expand_variables_supports_braced_dotted_process_env_keys() {
        let parsed = EnvMap::from([("VALUE".to_owned(), "${A.B}".to_owned())]);
        let process_env = HashMap::from([("A.B".to_owned(), "dot".to_owned())]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(process_env),
            },
        )
        .expect("expands");

        assert_eq!(expanded.get("VALUE"), Some(&"dot".to_owned()));
    }

    #[test]
    fn expand_variables_resolves_recursive_references_to_empty_like_dotenv_expand() {
        let parsed = EnvMap::from([
            ("FIRST".to_owned(), "$SECOND".to_owned()),
            ("SECOND".to_owned(), "${FIRST}".to_owned()),
        ]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(HashMap::new()),
            },
        )
        .expect("expands");

        assert_eq!(expanded.get("FIRST"), Some(&"".to_owned()));
        assert_eq!(expanded.get("SECOND"), Some(&"".to_owned()));
    }

    #[test]
    fn expand_variables_expands_matching_process_env_value_from_parsed() {
        let parsed = EnvMap::from([
            ("HOST".to_owned(), "myapp.test".to_owned()),
            ("URL".to_owned(), "https://$HOST".to_owned()),
        ]);
        let process_env = HashMap::from([("URL".to_owned(), "https://$HOST".to_owned())]);

        let expanded = expand_variables_with_options(
            &parsed,
            ExpandOptions {
                process_env: Some(process_env),
            },
        )
        .expect("expands");

        assert_eq!(expanded.get("URL"), Some(&"https://myapp.test".to_owned()));
    }

    #[test]
    fn register_as_carries_key_and_provider_metadata() {
        let registered = register_as("database", || json!({"host": "localhost"}));

        assert_eq!(registered.key(), "database");
        assert_eq!(registered.config_token(), "CONFIGURATION(database)");
        assert_eq!(
            create_registered_config_provider(&registered),
            ConfigProviderDescriptor {
                provide: "CONFIGURATION(database)".to_owned(),
                inject: Vec::new(),
            }
        );
        assert_eq!(
            get_registration_token(&registered),
            "database",
            "metadata token is available to mergePartial"
        );
    }

    #[test]
    fn token_helpers_accept_symbol_equivalent_keys_and_metadata() {
        let symbol = crate::settings::types::SymbolKey::new("database");
        let registered = register_as(symbol.clone(), || json!({"host": "localhost"}));

        assert_eq!(get_config_token(&symbol), "CONFIGURATION(Symbol(database))");
        assert_eq!(registered.key(), "Symbol(database)");
        assert!(registered.registration_key().is_symbol());
        assert_eq!(
            create_config_provider_with_metadata(Some(registered.config_token()), "fallback"),
            ConfigProviderDescriptor {
                provide: "CONFIGURATION(Symbol(database))".to_owned(),
                inject: Vec::new(),
            }
        );
        assert_eq!(
            create_config_provider_with_metadata(None, "fallback"),
            ConfigProviderDescriptor {
                provide: "CONFIGURATION(fallback)".to_owned(),
                inject: Vec::new(),
            }
        );
    }
}
