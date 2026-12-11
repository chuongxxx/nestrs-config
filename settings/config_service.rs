//! Port of `nestjs-config-upstream/lib/config.service.ts`.
//!
//! Upstream `ConfigService` is constructed and injected by Nest's runtime DI
//! container. Rust callers construct it directly or via `ConfigModule`
//! metadata; decorators, reflection metadata, and runtime injection are not
//! part of this crate.

use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Map, Value};
use thiserror::Error;
use tokio::sync::broadcast;

use crate::settings::utils;

/// Upstream `VALIDATED_ENV_PROPNAME` host property read by `ConfigService#get`.
pub const VALIDATED_ENV_PROPNAME: &str = "_PROCESS_ENV_VALIDATED";

/// JSON object map used by the Rust service instead of plain JavaScript object.
pub type ConfigMap = Map<String, Value>;

/// Service-level parser shape for env files.
///
/// This adapts upstream parser behavior to return `Result<ConfigMap,
/// ConfigError>` so file reparsing in `set()` can report errors.
pub type Parser = Arc<dyn Fn(&[u8]) -> Result<ConfigMap, ConfigError> + Send + Sync>;

/// Rust event emitted for upstream `ConfigService.changes$`.
///
/// Upstream uses an RxJS `Subject`; Rust exposes these through
/// `tokio::sync::broadcast`.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigChangeEvent {
    /// Dotted property path that changed.
    pub path: String,
    /// Previous value, if the path existed.
    pub old_value: Option<Value>,
    /// New value assigned to the path.
    pub new_value: Value,
}

/// Errors raised by the Rust `ConfigService` API.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Upstream `getOrThrow()` missing-key error.
    #[error("Configuration key \"{0}\" does not exist")]
    MissingKey(String),
    /// Env parser adapter failed while reparsing configured env files.
    #[error("failed to parse env file: {0}")]
    ParseEnv(String),
    /// Env file could not be read while updating interpolated values.
    #[error("failed to read env file `{path}`: {source}")]
    ReadEnv {
        /// Display path of the env file.
        path: String,
        /// Original I/O error.
        source: std::io::Error,
    },
}

/// Rust equivalent of upstream `ConfigService`.
///
/// Lookup order follows upstream: internal config, validated env, process env,
/// then caller default. Runtime DI is replaced by explicit construction.
#[derive(Clone)]
pub struct ConfigService {
    internal_config: Value,
    cache: Value,
    changes: broadcast::Sender<ConfigChangeEvent>,
    skip_process_env: bool,
    is_cache_enabled: bool,
    env_file_paths: Vec<PathBuf>,
    parser: Parser,
}

impl Default for ConfigService {
    fn default() -> Self {
        Self::new(Value::Object(Map::new()))
    }
}

impl ConfigService {
    /// Creates a service with the given internal configuration host object.
    pub fn new(internal_config: Value) -> Self {
        let (changes, _) = broadcast::channel(32);

        Self {
            internal_config,
            cache: Value::Object(Map::new()),
            changes,
            skip_process_env: false,
            is_cache_enabled: false,
            env_file_paths: Vec::new(),
            parser: default_parser(),
        }
    }

    /// Subscribes to upstream `changes$` using a Tokio broadcast receiver.
    pub fn changes(&self) -> broadcast::Receiver<ConfigChangeEvent> {
        self.changes.subscribe()
    }

    /// Returns whether process env lookups are cached.
    pub fn is_cache_enabled(&self) -> bool {
        self.is_cache_enabled
    }

    /// Enables or disables upstream `cache` behavior.
    pub fn set_cache_enabled(&mut self, value: bool) {
        self.is_cache_enabled = value;
    }

    /// Returns whether process env lookup is skipped.
    pub fn skip_process_env(&self) -> bool {
        self.skip_process_env
    }

    /// Sets the Rust equivalent of upstream `skipProcessEnv`.
    pub fn set_skip_process_env(&mut self, value: bool) {
        self.skip_process_env = value;
    }

    /// Rust equivalent of upstream `ConfigService#get(propertyPath)`.
    pub fn get(&mut self, property_path: impl AsRef<str>) -> Option<Value> {
        self.get_inner(property_path.as_ref(), None)
    }

    /// Rust named method for upstream `get(propertyPath, defaultValue)`.
    pub fn get_or_default(
        &mut self,
        property_path: impl AsRef<str>,
        default_value: Value,
    ) -> Value {
        self.get_inner(property_path.as_ref(), Some(default_value.clone()))
            .unwrap_or(default_value)
    }

    /// Rust equivalent of upstream `ConfigService#getOrThrow(propertyPath)`.
    pub fn get_or_throw(&mut self, property_path: impl AsRef<str>) -> Result<Value, ConfigError> {
        let property_path = property_path.as_ref();
        self.get(property_path)
            .ok_or_else(|| ConfigError::MissingKey(property_path.to_string()))
    }

    /// Rust named method for upstream `getOrThrow(path, defaultValue)`.
    pub fn get_or_throw_with_default(
        &mut self,
        property_path: impl AsRef<str>,
        default_value: Value,
    ) -> Result<Value, ConfigError> {
        Ok(self.get_or_default(property_path, default_value))
    }

    /// Rust equivalent of upstream `ConfigService#set(propertyPath, value)`.
    ///
    /// Process environment mutation is explicit in Rust and this method can
    /// return parser/I/O errors while updating interpolated env-file values.
    pub fn set(&mut self, property_path: impl AsRef<str>, value: Value) -> Result<(), ConfigError> {
        let property_path = property_path.as_ref();
        let old_value = self.get(property_path);

        set_path(&mut self.internal_config, property_path, value.clone());

        let env_value = value_to_env_string(&value);
        // Rust 2024 marks process environment mutation as unsafe because it is
        // process-global. ConfigService mirrors NestJS' mutable process.env API.
        unsafe {
            env::set_var(property_path, &env_value);
        }
        self.update_interpolated_env(property_path, &env_value)?;

        if self.is_cache_enabled {
            set_path(&mut self.cache, property_path, value.clone());
        }

        let _ = self.changes.send(ConfigChangeEvent {
            path: property_path.to_string(),
            old_value,
            new_value: value,
        });

        Ok(())
    }

    /// Sets env files used when `set()` updates interpolated process env keys.
    pub fn set_env_file_paths<I, P>(&mut self, paths: I)
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        self.env_file_paths = paths.into_iter().map(Into::into).collect();
    }

    /// Sets the service-level parser for env file bytes.
    pub fn set_parser<F>(&mut self, parser: F)
    where
        F: Fn(&[u8]) -> Result<ConfigMap, ConfigError> + Send + Sync + 'static,
    {
        self.parser = Arc::new(parser);
    }

    /// Adapts the upstream utility parser shape used by `utils`.
    pub fn set_utils_parser(&mut self, parser: utils::Parser) {
        self.parser = Arc::new(move |bytes| {
            parser(bytes)
                .map(env_map_to_config_map)
                .map_err(|error| ConfigError::ParseEnv(error.to_string()))
        });
    }

    /// Adapts the public `types::Parser` shape used by module options.
    pub fn set_types_parser(&mut self, parser: crate::settings::types::Parser) {
        self.parser = Arc::new(move |bytes| Ok(index_map_to_config_map(parser(bytes))));
    }

    fn get_inner(&mut self, property_path: &str, default_value: Option<Value>) -> Option<Value> {
        if let Some(internal_value) = get_path(&self.internal_config, property_path) {
            return Some(internal_value.clone());
        }

        if let Some(validated_env) = get_path(&self.internal_config, VALIDATED_ENV_PROPNAME)
            && let Some(validated_env_value) = get_path(validated_env, property_path)
        {
            return Some(validated_env_value.clone());
        }

        if !self.skip_process_env
            && let Some(process_env_value) =
                self.get_from_process_env(property_path, default_value.as_ref())
        {
            return Some(process_env_value);
        }

        default_value
    }

    fn get_from_process_env(
        &mut self,
        property_path: &str,
        default_value: Option<&Value>,
    ) -> Option<Value> {
        if self.is_cache_enabled && has_path(&self.cache, property_path) {
            return get_path(&self.cache, property_path)
                .cloned()
                .or_else(|| default_value.cloned());
        }

        let process_value = env::var(property_path).ok().map(Value::String);
        if let Some(value) = &process_value {
            set_path(&mut self.cache, property_path, value.clone());
        }

        process_value
    }

    fn update_interpolated_env(&self, property_path: &str, value: &str) -> Result<(), ConfigError> {
        let mut config = Map::new();

        for env_file_path in &self.env_file_paths {
            if !env_file_path.exists() {
                continue;
            }

            let parsed = self.parse_env_file(env_file_path)?;
            let previous = config;
            config = parsed;
            config.extend(previous);

            let raw_parsed = parse_raw_env_file(env_file_path)?;
            config.extend(raw_parsed);
        }

        let braced = format!("${{{property_path}}}");
        let plain = format!("${property_path}");

        for (key, raw_value) in config {
            let Some(raw_value) = raw_value.as_str() else {
                continue;
            };

            if raw_value.contains(&braced) || raw_value.contains(&plain) {
                let interpolated = raw_value.replace(&braced, value).replace(&plain, value);
                unsafe {
                    env::set_var(key, interpolated);
                }
            }
        }

        Ok(())
    }

    fn parse_env_file(&self, path: &Path) -> Result<ConfigMap, ConfigError> {
        let bytes = fs::read(path).map_err(|source| ConfigError::ReadEnv {
            path: path.display().to_string(),
            source,
        })?;

        (self.parser)(&bytes)
    }
}

fn default_parser() -> Parser {
    let parser = utils::get_default_parser();
    Arc::new(move |bytes| {
        parser(bytes)
            .map(env_map_to_config_map)
            .map_err(|error| ConfigError::ParseEnv(error.to_string()))
    })
}

fn get_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if let Some(found) = utils::get_path(value, path) {
        return Some(found);
    }

    if path.is_empty() {
        return Some(value);
    }

    let mut current = value;
    for segment in path.split('.') {
        match current {
            Value::Object(map) => current = map.get(segment)?,
            Value::Array(values) => {
                let index = segment.parse::<usize>().ok()?;
                current = values.get(index)?;
            }
            _ => return None,
        }
    }

    Some(current)
}

fn has_path(value: &Value, path: &str) -> bool {
    utils::has_path(value, path) || get_path(value, path).is_some()
}

fn set_path(value: &mut Value, path: &str, new_value: Value) {
    utils::set_path(value, path, new_value);
}

fn value_to_env_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

fn env_map_to_config_map(env_map: utils::EnvMap) -> ConfigMap {
    env_map
        .into_iter()
        .map(|(key, value)| (key, Value::String(value)))
        .collect()
}

fn index_map_to_config_map(index_map: crate::settings::types::ConfigObject) -> ConfigMap {
    index_map.into_iter().collect()
}

fn parse_raw_env_file(path: &Path) -> Result<ConfigMap, ConfigError> {
    let content = fs::read_to_string(path).map_err(|source| ConfigError::ReadEnv {
        path: path.display().to_string(),
        source,
    })?;
    let mut parsed = Map::new();

    for line in content.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        parsed.insert(
            key.trim().to_string(),
            Value::String(unquote_raw_env_value(value.trim()).to_string()),
        );
    }

    Ok(parsed)
}

fn unquote_raw_env_value(value: &str) -> &str {
    let quoted = (value.starts_with('"') && value.ends_with('"'))
        || (value.starts_with('\'') && value.ends_with('\''));
    if quoted && value.len() >= 2 {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEST_ID: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn get_uses_internal_validated_process_then_default_order() {
        set_env("CONFIG_SERVICE_ORDER_PROCESS", "process");

        let mut service = ConfigService::new(json!({
            "internal": { "key": "internal" },
            VALIDATED_ENV_PROPNAME: {
                "validated": { "key": "validated" }
            }
        }));

        assert_eq!(service.get("internal.key"), Some(json!("internal")));
        assert_eq!(service.get("validated.key"), Some(json!("validated")));
        assert_eq!(
            service.get("CONFIG_SERVICE_ORDER_PROCESS"),
            Some(json!("process"))
        );
        assert_eq!(
            service.get_or_default("missing.key", json!("fallback")),
            json!("fallback")
        );

        remove_env("CONFIG_SERVICE_ORDER_PROCESS");
    }

    #[test]
    fn get_treats_null_as_present_and_missing_path_as_default() {
        let mut service = ConfigService::new(json!({
            "database": {
                "host": null
            },
            "items": [
                { "name": "first" }
            ]
        }));

        assert_eq!(service.get("database.host"), Some(Value::Null));
        assert_eq!(
            service.get_or_default("database.port", json!(5432)),
            json!(5432)
        );
        assert_eq!(service.get("items.0.name"), Some(json!("first")));
    }

    #[test]
    fn internal_config_precedes_validated_env_and_validated_env_precedes_process_env() {
        set_env("CONFIG_SERVICE_PRECEDENCE", "process");

        let mut service = ConfigService::new(json!({
            "CONFIG_SERVICE_PRECEDENCE": "internal",
            "onlyValidated": null,
            VALIDATED_ENV_PROPNAME: {
                "CONFIG_SERVICE_PRECEDENCE": "validated",
                "onlyProcess": "validated",
                "onlyValidated": "validated-fallback"
            }
        }));
        set_env("onlyProcess", "process");

        assert_eq!(
            service.get("CONFIG_SERVICE_PRECEDENCE"),
            Some(json!("internal"))
        );
        assert_eq!(service.get("onlyProcess"), Some(json!("validated")));
        assert_eq!(service.get("onlyValidated"), Some(Value::Null));

        remove_env("CONFIG_SERVICE_PRECEDENCE");
        remove_env("onlyProcess");
    }

    #[test]
    fn get_or_throw_errors_when_missing() {
        let mut service = ConfigService::default();

        let error = service.get_or_throw("missing").unwrap_err();

        assert_eq!(
            error.to_string(),
            "Configuration key \"missing\" does not exist"
        );
    }

    #[test]
    fn skip_process_env_ignores_environment_values() {
        set_env("CONFIG_SERVICE_SKIP_PROCESS", "process");
        let mut service = ConfigService::default();
        service.set_skip_process_env(true);

        assert_eq!(service.get("CONFIG_SERVICE_SKIP_PROCESS"), None);
        assert_eq!(
            service.get_or_default("CONFIG_SERVICE_SKIP_PROCESS", json!("fallback")),
            json!("fallback")
        );

        remove_env("CONFIG_SERVICE_SKIP_PROCESS");
    }

    #[test]
    fn cache_keeps_first_process_env_value() {
        set_env("CONFIG_SERVICE_CACHE", "first");
        let mut service = ConfigService::default();
        service.set_cache_enabled(true);

        assert_eq!(service.get("CONFIG_SERVICE_CACHE"), Some(json!("first")));
        set_env("CONFIG_SERVICE_CACHE", "second");
        assert_eq!(service.get("CONFIG_SERVICE_CACHE"), Some(json!("first")));

        remove_env("CONFIG_SERVICE_CACHE");
    }

    #[test]
    fn disabled_cache_does_not_freeze_process_env_until_enabled() {
        set_env("CONFIG_SERVICE_CACHE_TOGGLE", "first");
        let mut service = ConfigService::default();

        assert_eq!(
            service.get("CONFIG_SERVICE_CACHE_TOGGLE"),
            Some(json!("first"))
        );
        set_env("CONFIG_SERVICE_CACHE_TOGGLE", "second");
        assert_eq!(
            service.get("CONFIG_SERVICE_CACHE_TOGGLE"),
            Some(json!("second"))
        );

        service.set_cache_enabled(true);
        assert_eq!(
            service.get("CONFIG_SERVICE_CACHE_TOGGLE"),
            Some(json!("second"))
        );
        set_env("CONFIG_SERVICE_CACHE_TOGGLE", "third");
        assert_eq!(
            service.get("CONFIG_SERVICE_CACHE_TOGGLE"),
            Some(json!("second"))
        );

        remove_env("CONFIG_SERVICE_CACHE_TOGGLE");
    }

    #[test]
    fn set_updates_config_cache_process_env_and_emits_change() {
        let mut service = ConfigService::new(json!({ "feature": { "enabled": false } }));
        service.set_cache_enabled(true);
        let mut changes = service.changes();

        service.set("feature.enabled", json!(true)).unwrap();

        assert_eq!(service.get("feature.enabled"), Some(json!(true)));
        assert_eq!(env::var("feature.enabled").unwrap(), "true");

        let event = changes.blocking_recv().unwrap();
        assert_eq!(event.path, "feature.enabled");
        assert_eq!(event.old_value, Some(json!(false)));
        assert_eq!(event.new_value, json!(true));

        remove_env("feature.enabled");
    }

    #[test]
    fn set_updates_interpolated_env_values_from_env_files() {
        let path = temp_env_path("interpolated");
        fs::write(
            &path,
            "NESTRS_SERVICE_HOST=localhost\nNESTRS_SERVICE_URL=http://${NESTRS_SERVICE_HOST}:3000\nNESTRS_SERVICE_ALT=$NESTRS_SERVICE_HOST/api\n",
        )
        .unwrap();

        let mut service = ConfigService::default();
        service.set_env_file_paths([path.clone()]);

        service
            .set("NESTRS_SERVICE_HOST", json!("example.test"))
            .unwrap();

        assert_eq!(
            env::var("NESTRS_SERVICE_URL").unwrap(),
            "http://example.test:3000"
        );
        assert_eq!(env::var("NESTRS_SERVICE_ALT").unwrap(), "example.test/api");

        remove_env("NESTRS_SERVICE_HOST");
        remove_env("NESTRS_SERVICE_URL");
        remove_env("NESTRS_SERVICE_ALT");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn parser_adapters_accept_utils_and_types_parser_shapes() {
        let path = temp_env_path("parser_adapter");
        fs::write(&path, "FROM_FILE=utils\n").unwrap();

        let mut service = ConfigService::default();
        service.set_env_file_paths([path.clone()]);
        service.set_utils_parser(utils::get_default_parser());

        service.set("FROM_FILE", json!("changed")).unwrap();
        assert_eq!(env::var("FROM_FILE").unwrap(), "changed");

        let parser: crate::settings::types::Parser = Arc::new(|_| {
            crate::settings::types::ConfigObject::from([(
                "FROM_TYPES".to_owned(),
                json!("hello ${FROM_FILE}"),
            )])
        });
        service.set_env_file_paths([path.clone()]);
        service.set_types_parser(parser);
        service.set("FROM_FILE", json!("types")).unwrap();

        assert_eq!(env::var("FROM_TYPES").unwrap(), "hello types");

        remove_env("FROM_FILE");
        remove_env("FROM_TYPES");
        let _ = fs::remove_file(path);
    }

    fn set_env(key: &str, value: &str) {
        unsafe {
            env::set_var(key, value);
        }
    }

    fn remove_env(key: &str) {
        unsafe {
            env::remove_var(key);
        }
    }

    fn temp_env_path(name: &str) -> PathBuf {
        let unique = TEST_ID.fetch_add(1, Ordering::SeqCst);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("nestrs_config_service_{name}_{nanos}_{unique}.env"))
    }
}
