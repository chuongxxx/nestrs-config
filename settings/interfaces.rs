//! Public interfaces ported from upstream `lib/interfaces/*`.
//!
//! These mirror TypeScript interface names while using Rust-native structs,
//! traits, and builders. Upstream decorators, reflection metadata, and runtime
//! DI are intentionally represented as explicit values elsewhere in this crate.

use crate::settings::types::{ConfigKey, ConfigObject, Parser};
use serde_json::Value;
use std::{collections::BTreeMap, fmt, sync::Arc};

/// Rust equivalent of upstream `ConfigFactory<T> = () => T | Promise<T>`.
///
/// Async factories can be awaited by higher-level module code before returning a
/// `ConfigObject`; this core alias stays synchronous to avoid imposing a runtime.
pub type ConfigFactory = Arc<dyn Fn() -> ConfigObject + Send + Sync + 'static>;

/// Custom environment validation function from upstream `validate`.
pub type ValidateFn = Arc<dyn Fn(ConfigObject) -> ConfigObject + Send + Sync + 'static>;

/// Validation failure produced by a Rust validation adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    pub message: String,
}

impl ValidationError {
    /// Creates a validation error with a displayable message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ValidationError {}

/// Result returned by a Rust validation adapter.
pub type ValidationResult = Result<ConfigObject, ValidationError>;

/// Dependency-free replacement shape for upstream Joi schemas.
///
/// Libraries can implement this trait directly, or callers can pass an
/// `Arc<dyn Fn(ConfigObject, &SchemaValidationOptions) -> ValidationResult>`.
pub trait ConfigValidator: Send + Sync {
    /// Validates and optionally transforms a config object.
    fn validate(&self, config: ConfigObject, options: &SchemaValidationOptions)
    -> ValidationResult;
}

impl<F> ConfigValidator for F
where
    F: for<'a> Fn(ConfigObject, &'a SchemaValidationOptions) -> ValidationResult + Send + Sync,
{
    fn validate(
        &self,
        config: ConfigObject,
        options: &SchemaValidationOptions,
    ) -> ValidationResult {
        self(config, options)
    }
}

/// Rust adapter for upstream `validationSchema`.
pub type ValidationSchema = Arc<dyn ConfigValidator + 'static>;

/// Dependency-free schema adapter for `validationSchema`.
///
/// This is not a Joi clone. It is a small Rust-native schema shape that covers
/// the portable parts Nest users commonly rely on at bootstrap: required keys,
/// basic JSON types, defaults, unknown-key handling, and aggregated errors.
///
/// Accepted JSON shape:
///
/// ```text
/// {
///   "properties": {
///     "PORT": { "type": "number", "required": true, "default": 3000 },
///     "HOST": "string"
///   },
///   "required": ["HOST"]
/// }
/// ```
///
/// If `properties` is omitted, the top-level object is treated as the property
/// map so simple raw values remain easy to adapt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JsonValidationSchema {
    properties: BTreeMap<String, JsonSchemaProperty>,
}

impl JsonValidationSchema {
    /// Creates an empty Rust JSON validation schema.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a property rule to the schema.
    pub fn property(mut self, key: impl Into<String>, property: JsonSchemaProperty) -> Self {
        self.properties.insert(key.into(), property);
        self
    }

    /// Parses the dependency-free JSON schema shape used by this port.
    pub fn from_value(value: Value) -> Result<Self, ValidationError> {
        let object = value
            .as_object()
            .ok_or_else(|| ValidationError::new("validation schema must be a JSON object"))?;
        let properties_value = object.get("properties").unwrap_or(&value);
        let properties = properties_value.as_object().ok_or_else(|| {
            ValidationError::new("validation schema properties must be a JSON object")
        })?;

        let mut schema = Self::new();
        for (key, property_value) in properties {
            if key == "required" || key == "properties" {
                continue;
            }

            schema = schema.property(key.clone(), JsonSchemaProperty::from_value(property_value)?);
        }

        if let Some(required) = object.get("required") {
            let required = required.as_array().ok_or_else(|| {
                ValidationError::new("validation schema required must be an array")
            })?;
            for key in required {
                let key = key.as_str().ok_or_else(|| {
                    ValidationError::new("validation schema required entries must be strings")
                })?;
                schema
                    .properties
                    .entry(key.to_string())
                    .or_default()
                    .required = true;
            }
        }

        Ok(schema)
    }

    /// Converts this schema into the public validation adapter type.
    pub fn into_validation_schema(self) -> ValidationSchema {
        Arc::new(self)
    }
}

impl TryFrom<Value> for JsonValidationSchema {
    type Error = ValidationError;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        Self::from_value(value)
    }
}

impl ConfigValidator for JsonValidationSchema {
    fn validate(
        &self,
        mut config: ConfigObject,
        options: &SchemaValidationOptions,
    ) -> ValidationResult {
        let mut errors = Vec::new();

        if !options.allow_unknown {
            for key in config.keys() {
                if !self.properties.contains_key(key) {
                    push_schema_error(&mut errors, options, format!("\"{key}\" is not allowed"))?;
                }
            }
        }

        for (key, property) in &self.properties {
            match config.get(key) {
                Some(value) => {
                    if let Some(expected_type) = property.value_type
                        && !expected_type.matches(value)
                    {
                        push_schema_error(
                            &mut errors,
                            options,
                            format!("\"{key}\" must be a {expected_type}"),
                        )?;
                    }
                }
                None => {
                    if let Some(default_value) = &property.default {
                        config.insert(key.clone(), default_value.clone());
                    } else if property.required {
                        push_schema_error(&mut errors, options, format!("\"{key}\" is required"))?;
                    }
                }
            }
        }

        if errors.is_empty() {
            Ok(config)
        } else {
            Err(ValidationError::new(errors.join("; ")))
        }
    }
}

fn push_schema_error(
    errors: &mut Vec<String>,
    options: &SchemaValidationOptions,
    message: String,
) -> Result<(), ValidationError> {
    if options.abort_early {
        Err(ValidationError::new(message))
    } else {
        errors.push(message);
        Ok(())
    }
}

/// Property rule used by [`JsonValidationSchema`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JsonSchemaProperty {
    /// Expected JSON value type, if constrained.
    pub value_type: Option<JsonSchemaValueType>,
    /// Whether the key must be present.
    pub required: bool,
    /// Default value inserted when the key is absent.
    pub default: Option<Value>,
}

impl JsonSchemaProperty {
    /// Creates an unconstrained optional property rule.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the expected JSON value type.
    pub fn value_type(mut self, value_type: JsonSchemaValueType) -> Self {
        self.value_type = Some(value_type);
        self
    }

    /// Marks this property as required.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Sets a default inserted during validation when the key is absent.
    pub fn default_value(mut self, value: Value) -> Self {
        self.default = Some(value);
        self
    }

    fn from_value(value: &Value) -> Result<Self, ValidationError> {
        if let Some(value_type) = value.as_str() {
            return Ok(Self::new().value_type(JsonSchemaValueType::parse(value_type)?));
        }

        let object = value.as_object().ok_or_else(|| {
            ValidationError::new("validation schema property must be a string or object")
        })?;

        let mut property = Self::new();
        if let Some(value_type) = object.get("type") {
            let value_type = value_type.as_str().ok_or_else(|| {
                ValidationError::new("validation schema property type must be a string")
            })?;
            property.value_type = Some(JsonSchemaValueType::parse(value_type)?);
        }
        if let Some(required) = object.get("required") {
            property.required = required.as_bool().ok_or_else(|| {
                ValidationError::new("validation schema property required must be a boolean")
            })?;
        }
        if let Some(default_value) = object.get("default") {
            property.default = Some(default_value.clone());
        }

        Ok(property)
    }
}

/// JSON value types accepted by the Rust schema adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonSchemaValueType {
    String,
    Number,
    Integer,
    Boolean,
    Array,
    Object,
    Null,
}

impl JsonSchemaValueType {
    fn parse(value: &str) -> Result<Self, ValidationError> {
        match value {
            "string" => Ok(Self::String),
            "number" => Ok(Self::Number),
            "integer" => Ok(Self::Integer),
            "boolean" | "bool" => Ok(Self::Boolean),
            "array" => Ok(Self::Array),
            "object" => Ok(Self::Object),
            "null" => Ok(Self::Null),
            other => Err(ValidationError::new(format!(
                "unsupported validation schema type `{other}`"
            ))),
        }
    }

    fn matches(self, value: &Value) -> bool {
        match self {
            Self::String => value.is_string(),
            Self::Number => value.is_number(),
            Self::Integer => value.as_i64().is_some() || value.as_u64().is_some(),
            Self::Boolean => value.is_boolean(),
            Self::Array => value.is_array(),
            Self::Object => value.is_object(),
            Self::Null => value.is_null(),
        }
    }
}

impl fmt::Display for JsonSchemaValueType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
            Self::Array => "array",
            Self::Object => "object",
            Self::Null => "null",
        };
        f.write_str(value)
    }
}

/// Typed subset of Joi validation options whose defaults matter to Nest parity.
#[derive(Clone, Debug, PartialEq)]
pub struct SchemaValidationOptions {
    pub allow_unknown: bool,
    pub abort_early: bool,
    pub raw: Option<Value>,
}

impl Default for SchemaValidationOptions {
    fn default() -> Self {
        Self {
            allow_unknown: true,
            abort_early: false,
            raw: None,
        }
    }
}

impl SchemaValidationOptions {
    /// Builds options from upstream Joi-style JSON option names.
    pub fn from_json(value: Value) -> Self {
        let allow_unknown = value
            .get("allowUnknown")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let abort_early = value
            .get("abortEarly")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        Self {
            allow_unknown,
            abort_early,
            raw: Some(value),
        }
    }
}

/// Represents a change in the configuration object.
///
/// Ported from upstream `ConfigChangeEvent`.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigChangeEvent<OldValue = Value, NewValue = Value> {
    pub path: String,
    pub old_value: OldValue,
    pub new_value: NewValue,
}

impl<OldValue, NewValue> ConfigChangeEvent<OldValue, NewValue> {
    /// Creates an event equivalent to upstream `ConfigChangeEvent`.
    pub fn new(path: impl Into<String>, old_value: OldValue, new_value: NewValue) -> Self {
        Self {
            path: path.into(),
            old_value,
            new_value,
        }
    }
}

/// Change event variant that preserves the original string/symbol key.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigKeyChangeEvent<OldValue = Value, NewValue = Value> {
    pub key: ConfigKey,
    pub path: String,
    pub old_value: OldValue,
    pub new_value: NewValue,
}

impl<OldValue, NewValue> ConfigKeyChangeEvent<OldValue, NewValue> {
    /// Creates a key-preserving change event for string or symbol tokens.
    pub fn new(key: impl Into<ConfigKey>, old_value: OldValue, new_value: NewValue) -> Self {
        let key = key.into();
        let path = key.token_text();

        Self {
            key,
            path,
            old_value,
            new_value,
        }
    }
}

/// Options passed to `ConfigModule::forRoot` in upstream NestJS.
///
/// Joi-specific fields are represented as JSON values so callers can adapt them
/// to the validation layer chosen by the Rust module implementation.
#[derive(Clone, Default)]
pub struct ConfigModuleOptions {
    pub cache: Option<bool>,
    pub is_global: Option<bool>,
    pub ignore_env_file: Option<bool>,
    pub ignore_env_vars: Option<bool>,
    pub env_file_path: Option<EnvFilePath>,
    pub validate: Option<ValidateFn>,
    pub validate_predefined: Option<bool>,
    pub skip_process_env: Option<bool>,
    pub validation_schema: Option<Value>,
    pub validation_options: Option<Value>,
    pub validation_schema_adapter: Option<ValidationSchema>,
    pub load: Vec<ConfigFactory>,
    pub expand_variables: Option<ExpandVariables>,
    pub override_env: Option<bool>,
    pub parser: Option<Parser>,
}

impl ConfigModuleOptions {
    /// Creates default Rust options for upstream `ConfigModuleOptions`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets upstream `envFilePath`.
    pub fn with_env_file_path(mut self, env_file_path: impl Into<EnvFilePath>) -> Self {
        self.env_file_path = Some(env_file_path.into());
        self
    }

    /// Adds an upstream `load` config factory.
    pub fn with_load(mut self, factory: ConfigFactory) -> Self {
        self.load.push(factory);
        self
    }

    /// Sets upstream `validate`.
    pub fn with_validate(mut self, validate: ValidateFn) -> Self {
        self.validate = Some(validate);
        self
    }

    /// Sets the Rust adapter for upstream `validationSchema`.
    pub fn with_validation_schema_adapter(mut self, schema: ValidationSchema) -> Self {
        self.validation_schema_adapter = Some(schema);
        self
    }

    /// Stores raw upstream `validationSchema` data.
    pub fn with_validation_schema(mut self, schema: impl Into<Value>) -> Self {
        self.validation_schema = Some(schema.into());
        self
    }

    /// Parses and stores a dependency-free JSON validation schema.
    pub fn try_with_json_validation_schema(
        mut self,
        schema: impl Into<Value>,
    ) -> Result<Self, ValidationError> {
        let schema = schema.into();
        self.validation_schema_adapter =
            Some(JsonValidationSchema::from_value(schema.clone())?.into_validation_schema());
        self.validation_schema = Some(schema);
        Ok(self)
    }

    /// Returns upstream-compatible schema validation defaults.
    ///
    /// Nest uses `{ abortEarly: false, allowUnknown: true }` when no Joi options
    /// are supplied, and fills in `allowUnknown: true` when options are supplied
    /// without it.
    pub fn effective_schema_validation_options(&self) -> SchemaValidationOptions {
        self.validation_options
            .clone()
            .map(SchemaValidationOptions::from_json)
            .unwrap_or_default()
    }
}

/// Upstream `envFilePath?: string | string[]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvFilePath {
    Single(String),
    Multiple(Vec<String>),
}

impl EnvFilePath {
    /// Returns one or more upstream env file paths as a slice.
    pub fn as_slice(&self) -> &[String] {
        match self {
            Self::Single(path) => std::slice::from_ref(path),
            Self::Multiple(paths) => paths.as_slice(),
        }
    }
}

impl From<String> for EnvFilePath {
    fn from(value: String) -> Self {
        Self::Single(value)
    }
}

impl From<&str> for EnvFilePath {
    fn from(value: &str) -> Self {
        Self::Single(value.to_string())
    }
}

impl From<Vec<String>> for EnvFilePath {
    fn from(value: Vec<String>) -> Self {
        Self::Multiple(value)
    }
}

impl From<Vec<&str>> for EnvFilePath {
    fn from(value: Vec<&str>) -> Self {
        Self::Multiple(value.into_iter().map(str::to_string).collect())
    }
}

/// Upstream `expandVariables?: boolean | DotenvExpandOptions`.
#[derive(Clone, Debug, PartialEq)]
pub enum ExpandVariables {
    Enabled(bool),
    Options(Value),
}

impl From<bool> for ExpandVariables {
    fn from(value: bool) -> Self {
        Self::Enabled(value)
    }
}

impl From<Value> for ExpandVariables {
    fn from(value: Value) -> Self {
        Self::Options(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::types::config_object;
    use serde_json::json;

    #[test]
    fn env_file_path_preserves_single_and_multiple_shapes() {
        let single = EnvFilePath::from(".env");
        assert_eq!(single.as_slice(), &[".env".to_string()]);

        let multiple = EnvFilePath::from(vec![".env.local", ".env"]);
        assert_eq!(
            multiple.as_slice(),
            &[".env.local".to_string(), ".env".to_string()]
        );
    }

    #[test]
    fn config_change_event_maps_old_and_new_values() {
        let event = ConfigChangeEvent::new("database.host", json!("old"), json!("new"));

        assert_eq!(event.path, "database.host");
        assert_eq!(event.old_value, json!("old"));
        assert_eq!(event.new_value, json!("new"));
    }

    #[test]
    fn key_change_event_preserves_symbol_key_text() {
        let event = ConfigKeyChangeEvent::new(ConfigKey::symbol("database"), json!(1), json!(2));

        assert_eq!(event.path, "Symbol(database)");
        assert!(event.key.is_symbol());
        assert_eq!(event.old_value, json!(1));
        assert_eq!(event.new_value, json!(2));
    }

    #[test]
    fn module_options_can_store_factories_and_expand_options() {
        let factory: ConfigFactory = Arc::new(|| {
            let mut object = config_object();
            object.insert("feature".to_string(), json!(true));
            object
        });

        let options = ConfigModuleOptions::new()
            .with_env_file_path(vec![".env.local", ".env"])
            .with_load(factory);

        assert_eq!(options.load.len(), 1);
        assert_eq!(
            options.env_file_path.as_ref().unwrap().as_slice(),
            &[".env.local".to_string(), ".env".to_string()]
        );
    }

    #[test]
    fn schema_validation_options_default_to_upstream_values() {
        let options = ConfigModuleOptions::new();
        let defaults = options.effective_schema_validation_options();

        assert!(defaults.allow_unknown);
        assert!(!defaults.abort_early);
        assert_eq!(defaults.raw, None);
    }

    #[test]
    fn schema_validation_options_fill_missing_allow_unknown() {
        let mut options = ConfigModuleOptions::new();
        options.validation_options = Some(json!({ "abortEarly": true }));

        let defaults = options.effective_schema_validation_options();

        assert!(defaults.allow_unknown);
        assert!(defaults.abort_early);
        assert_eq!(defaults.raw, Some(json!({ "abortEarly": true })));
    }

    #[test]
    fn validation_schema_adapter_can_transform_config() {
        let adapter: ValidationSchema = Arc::new(
            |mut config: ConfigObject, options: &SchemaValidationOptions| -> ValidationResult {
                config.insert("allowUnknown".to_string(), json!(options.allow_unknown));
                Ok(config)
            },
        );
        let options = ConfigModuleOptions::new().with_validation_schema_adapter(adapter);
        let mut config = config_object();
        config.insert("port".to_string(), json!(3000));

        let validated = options
            .validation_schema_adapter
            .as_ref()
            .unwrap()
            .validate(config, &options.effective_schema_validation_options())
            .unwrap();

        assert_eq!(validated.get("allowUnknown"), Some(&json!(true)));
    }
}
