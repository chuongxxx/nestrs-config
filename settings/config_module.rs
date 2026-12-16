//! Port scaffold for upstream `lib/config.module.ts`.
//!
//! This module is self-contained until the service, utils, and type workers
//! merge their implementations. The public names mirror upstream concepts while
//! the data model stays Rust-native and compile-time friendly.
//!
//! Upstream `ConfigModule` relies on Nest decorators, reflection metadata, and
//! runtime dependency injection. The Rust port keeps equivalent source paths
//! and token names visible, but exposes explicit metadata structs and direct
//! function calls instead of decorators or a DI container.

use std::{
    env, fs,
    future::Future,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use serde_json::{Map, Value};
use thiserror::Error;

use crate::settings::config_host_module::{CONFIGURATION_SERVICE_TOKEN, CONFIGURATION_TOKEN};
use crate::settings::config_service::ConfigService;
use crate::settings::interfaces::{
    self, ConfigValidator, JsonValidationSchema, SchemaValidationOptions, ValidationError,
    ValidationSchema,
};
use crate::settings::types::{self, Parser as TypesParser};
use crate::settings::utils::{
    EnvMap, ExpandError, ExpandOptions, expand_variables_with_options, get_default_parser,
    merge_config_object, set_path,
};

/// Upstream injection token: `CONFIGURATION_LOADER`.
pub const CONFIGURATION_LOADER: &str = "CONFIGURATION_LOADER";

/// Upstream injection token: `VALIDATED_ENV_LOADER`.
pub const VALIDATED_ENV_LOADER: &str = "VALIDATED_ENV_LOADER";

/// Upstream host property: `VALIDATED_ENV_PROPNAME`.
pub const VALIDATED_ENV_PROPNAME: &str = "_PROCESS_ENV_VALIDATED";

static ENV_VARIABLES_LOADED: AtomicBool = AtomicBool::new(false);

/// JSON-like configuration object used by this bootstrap surface.
pub type ConfigObject = Map<String, Value>;

type ValidateConfigFn =
    dyn Fn(ConfigObject) -> Result<ConfigObject, ConfigModuleError> + Send + Sync;

/// Minimal metadata equivalent of Nest's upstream `DynamicModule`.
///
/// This replaces decorator/reflection-derived module metadata with explicit
/// Rust fields. Enable `nest-bridge` to convert it into sibling `nest::core`
/// metadata for workspace integration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicModule {
    pub module: &'static str,
    pub global: bool,
    pub imports: Vec<ModuleImport>,
    pub providers: Vec<ProviderDefinition>,
    pub exports: Vec<String>,
}

impl DynamicModule {}

/// Import entry in a dynamic module.
///
/// Mirrors upstream `imports` entries from `lib/config.module.ts`, represented
/// without Nest runtime reflection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleImport {
    Module(&'static str),
    Dynamic(Box<DynamicModule>),
}

/// Compact provider metadata that preserves the upstream provider token shape.
///
/// Upstream providers are consumed by Nest DI; Rust stores the same shape as
/// plain data for callers or later framework integration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDefinition {
    pub provide: String,
    pub kind: ProviderKind,
    pub inject: Vec<String>,
}

/// The provider shapes needed by `ConfigModule`, `ConfigHostModule`, and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderKind {
    Factory,
    Class(String),
    Existing(String),
    Value,
}

impl ProviderDefinition {
    /// Builds a factory provider descriptor for an upstream `useFactory`.
    #[must_use]
    pub fn factory(token: impl Into<String>) -> Self {
        Self {
            provide: token.into(),
            kind: ProviderKind::Factory,
            inject: Vec::new(),
        }
    }

    /// Builds a factory provider descriptor with upstream `inject` tokens.
    #[must_use]
    pub fn factory_with_inject(token: impl Into<String>, inject: Vec<String>) -> Self {
        Self {
            provide: token.into(),
            kind: ProviderKind::Factory,
            inject,
        }
    }

    /// Builds a class provider descriptor for an upstream `useClass` provider.
    #[must_use]
    pub fn class(token: impl Into<String>, class_name: impl Into<String>) -> Self {
        Self {
            provide: token.into(),
            kind: ProviderKind::Class(class_name.into()),
            inject: Vec::new(),
        }
    }

    /// Builds an alias provider descriptor for an upstream `useExisting`.
    #[must_use]
    pub fn existing(token: impl Into<String>, existing: impl Into<String>) -> Self {
        Self {
            provide: token.into(),
            kind: ProviderKind::Existing(existing.into()),
            inject: Vec::new(),
        }
    }
}

/// Rust equivalent of upstream `envFilePath?: string | string[]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvFilePath {
    Single(PathBuf),
    Multiple(Vec<PathBuf>),
}

impl EnvFilePath {
    fn into_paths(self) -> Vec<PathBuf> {
        match self {
            Self::Single(path) => vec![path],
            Self::Multiple(paths) => paths,
        }
    }
}

impl From<PathBuf> for EnvFilePath {
    fn from(value: PathBuf) -> Self {
        Self::Single(value)
    }
}

impl From<&str> for EnvFilePath {
    fn from(value: &str) -> Self {
        Self::Single(PathBuf::from(value))
    }
}

impl From<String> for EnvFilePath {
    fn from(value: String) -> Self {
        Self::Single(PathBuf::from(value))
    }
}

impl From<Vec<PathBuf>> for EnvFilePath {
    fn from(value: Vec<PathBuf>) -> Self {
        Self::Multiple(value)
    }
}

/// Partial config registration used by `for_root(load: ...)` and `for_feature`.
pub struct ConfigFactoryRegistration {
    /// Provider token generated from upstream `registerAs()` metadata.
    pub token: String,
    /// Rust closure replacing a TypeScript config factory function.
    pub factory: Box<dyn Fn() -> ConfigObject + Send + Sync>,
}

impl ConfigFactoryRegistration {
    /// Creates a Rust registration for an upstream `ConfigFactory`.
    #[must_use]
    pub fn new(
        token: impl Into<String>,
        factory: impl Fn() -> ConfigObject + Send + Sync + 'static,
    ) -> Self {
        Self {
            token: token.into(),
            factory: Box::new(factory),
        }
    }

    /// Registers configuration that has already been resolved by the caller.
    ///
    /// This is the Rust-friendly bridge for upstream async `load` factories:
    /// perform async I/O at the application edge, then pass the resolved object
    /// into the sync `ConfigModule` pipeline without requiring this crate to own
    /// or choose an async runtime.
    #[must_use]
    pub fn from_resolved(token: impl Into<String>, config: ConfigObject) -> Self {
        Self::new(token, move || config.clone())
    }

    /// Awaits an async config factory and returns a sync registration.
    ///
    /// The returned future is executor-agnostic. Callers can await it from
    /// Tokio, async-std, smol, a framework bootstrap future, or a test executor.
    pub async fn from_future<F>(token: impl Into<String>, future: F) -> Self
    where
        F: Future<Output = ConfigObject>,
    {
        Self::from_resolved(token, future.await)
    }

    /// Invokes and awaits an async config factory, then returns a sync
    /// registration for `ConfigModuleOptions::load`.
    pub async fn from_async_factory<F, Fut>(token: impl Into<String>, factory: F) -> Self
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ConfigObject>,
    {
        Self::from_future(token, factory()).await
    }

    /// Fallible variant of [`ConfigFactoryRegistration::from_future`].
    pub async fn try_from_future<F>(
        token: impl Into<String>,
        future: F,
    ) -> Result<Self, ConfigModuleError>
    where
        F: Future<Output = Result<ConfigObject, ConfigModuleError>>,
    {
        future
            .await
            .map(|config| Self::from_resolved(token, config))
    }

    /// Fallible variant of [`ConfigFactoryRegistration::from_async_factory`].
    pub async fn try_from_async_factory<F, Fut>(
        token: impl Into<String>,
        factory: F,
    ) -> Result<Self, ConfigModuleError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<ConfigObject, ConfigModuleError>>,
    {
        Self::try_from_future(token, factory()).await
    }
}

/// Options accepted by `ConfigModule::for_root`.
///
/// This maps upstream `ConfigModuleOptions` from
/// `lib/interfaces/config-module-options.interface.ts` into Rust fields.
/// Decorator/module metadata and runtime DI behavior are represented by
/// explicit metadata returned from `for_root`.
#[derive(Default)]
pub struct ConfigModuleOptions {
    pub cache: bool,
    pub is_global: bool,
    pub ignore_env_file: bool,
    pub ignore_env_vars: bool,
    pub env_file_path: Option<EnvFilePath>,
    pub validate_predefined: Option<bool>,
    pub skip_process_env: bool,
    pub load: Vec<ConfigFactoryRegistration>,
    pub expand_variables: bool,
    pub expand_variable_options: Option<ExpandOptions>,
    pub override_existing: bool,
    pub parser: Option<TypesParser>,
    pub validate: Option<Box<ValidateConfigFn>>,
    pub validation_schema: Option<Value>,
    pub validation_schema_adapter: Option<ValidationSchema>,
    pub validation_options: Option<SchemaValidationOptions>,
}

/// Errors produced by the Rust `ConfigModule` surface.
#[derive(Debug, Error)]
pub enum ConfigModuleError {
    /// Env file read failed while mirroring upstream env-file loading.
    #[error("failed to read env file `{path}`: {source}")]
    EnvFileRead {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// Legacy manual-line parser error kept for traceability.
    #[error("invalid .env line {line}: `{content}`")]
    InvalidEnvLine { line: usize, content: String },
    /// Dotenv parser failed for an env file.
    #[error("failed to parse env file `{path}`: {source}")]
    EnvFileParse {
        path: PathBuf,
        #[source]
        source: dotenvy::Error,
    },
    /// A dotenv value cannot be represented as an environment variable.
    #[error("environment variable {key:?} in {path:?} contains a NUL character")]
    EnvNul { path: PathBuf, key: String },
    /// Dotenv expansion failed.
    #[error("failed to expand env variables: {0}")]
    EnvExpand(#[from] ExpandError),
    /// Validation callback or schema adapter failed.
    #[error("config validation error: {0}")]
    Validation(String),
}

/// Resolved runtime state produced by `ConfigModule::for_root` style loading.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedConfigModule {
    /// Env file paths resolved from upstream `envFilePath`.
    pub env_file_paths: Vec<PathBuf>,
    /// Merged and validated env config.
    pub env_config: ConfigObject,
    /// Merged partial configs from upstream `load` factories.
    pub loaded_config: Value,
    /// Whether `env_config` came from an upstream validation hook/schema.
    pub validation_performed: bool,
}

/// Public API equivalent of upstream `ConfigModule`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConfigModule;

impl ConfigModule {
    /// Stable module name used by generated Nest-style app modules.
    #[must_use]
    pub const fn name() -> &'static str {
        "ConfigModule"
    }

    /// Returns whether `for_root` has completed env loading in this process.
    ///
    /// Upstream exposes `ConfigModule.envVariablesLoaded` as a promise; Rust
    /// uses a process-local readiness flag.
    #[must_use]
    pub fn env_variables_loaded() -> bool {
        ENV_VARIABLES_LOADED.load(Ordering::SeqCst)
    }

    /// Loads root configuration and returns Nest-like dynamic module metadata.
    ///
    /// Rust does not instantiate providers through runtime DI here; it returns
    /// explicit metadata equivalent to upstream `ConfigModule.forRoot()`.
    pub fn for_root(options: ConfigModuleOptions) -> Result<DynamicModule, ConfigModuleError> {
        let resolved = Self::resolve_root_configuration(&options)?;

        Self::assign_variables_to_process(&resolved.env_config, options.override_existing);

        ENV_VARIABLES_LOADED.store(true, Ordering::SeqCst);

        Ok(Self::dynamic_module_from_resolved(&options, &resolved))
    }

    /// Resolves env files, process env, validation, and `load` factories using
    /// upstream merge order, without constructing module metadata.
    pub fn resolve_root_configuration(
        options: &ConfigModuleOptions,
    ) -> Result<ResolvedConfigModule, ConfigModuleError> {
        let (paths, files) = Self::resolve_env_files(options)?;
        Self::resolve_root_with_files(options, paths, files)
    }

    fn resolve_env_files(
        options: &ConfigModuleOptions,
    ) -> Result<(Vec<PathBuf>, ConfigObject), ConfigModuleError> {
        let paths = Self::env_file_paths(options.env_file_path.as_ref())?;
        let files = if options.ignore_env_file {
            ConfigObject::new()
        } else {
            Self::load_env_file(
                &paths,
                options.parser.as_ref(),
                options.expand_variables,
                options.expand_variable_options.clone(),
            )?
        };
        Ok((paths, files))
    }

    fn resolve_root_with_files(
        options: &ConfigModuleOptions,
        env_file_paths: Vec<PathBuf>,
        env_config: ConfigObject,
    ) -> Result<ResolvedConfigModule, ConfigModuleError> {
        let input = Self::validation_input(options, env_config);
        let (env_config, validation_performed) = Self::validate_input(options, input)?;

        let mut loaded_config = Value::Object(Map::new());
        for registration in &options.load {
            let partial = Value::Object((registration.factory)());
            Self::merge_partial_value(&mut loaded_config, partial, Some(&registration.token));
        }

        Ok(ResolvedConfigModule {
            env_file_paths,
            env_config,
            loaded_config,
            validation_performed,
        })
    }

    fn validation_input(
        options: &ConfigModuleOptions,
        mut env_config: ConfigObject,
    ) -> ConfigObject {
        if !options.ignore_env_vars && options.validate_predefined != Some(false) {
            let mut process_env = Self::process_env_object();
            if options.expand_variables {
                process_env.retain(|key, value| {
                    !env_config.contains_key(key) || value.as_str() != Some("")
                });
            }
            env_config = if options.override_existing {
                merge_objects(process_env, env_config)
            } else {
                merge_objects(env_config, process_env)
            };
        }

        env_config
    }

    fn validate_input(
        options: &ConfigModuleOptions,
        mut env_config: ConfigObject,
    ) -> Result<(ConfigObject, bool), ConfigModuleError> {
        let mut validation_performed = false;
        if let Some(validate) = &options.validate {
            env_config = validate(env_config)?;
            validation_performed = true;
        } else if let Some(schema) = &options.validation_schema_adapter {
            let validation_options = options.validation_options.clone().unwrap_or_default();
            env_config = map_from_types_object(
                schema
                    .validate(types_object_from_map(env_config), &validation_options)
                    .map_err(ConfigModuleError::from)?,
            );
            validation_performed = true;
        } else if let Some(schema) = &options.validation_schema {
            let validation_options = options.validation_options.clone().unwrap_or_default();
            let schema = JsonValidationSchema::from_value(schema.clone())?;
            env_config = map_from_types_object(
                schema
                    .validate(types_object_from_map(env_config), &validation_options)
                    .map_err(ConfigModuleError::from)?,
            );
            validation_performed = true;
        }

        Ok((env_config, validation_performed))
    }

    /// Builds a `ConfigService` configured the same way as the upstream
    /// `ConfigService` provider factory in `forRoot`.
    pub fn create_config_service(
        options: &ConfigModuleOptions,
    ) -> Result<ConfigService, ConfigModuleError> {
        let resolved = Self::resolve_root_configuration(options)?;
        Self::assign_variables_to_process(&resolved.env_config, options.override_existing);
        Self::config_service_from_resolved(options, &resolved)
    }

    /// Captures environment and configured values without changing process
    /// environment or reading it again after startup.
    pub fn create_config_service_snapshot(
        mut options: ConfigModuleOptions,
    ) -> Result<ConfigService, ConfigModuleError> {
        options.skip_process_env = true;
        let resolved = Self::resolve_root_configuration(&options)?;
        Self::config_service_from_resolved(&options, &resolved)
    }

    /// Native DI path. Model bootstrap env assignments in the service, not by
    /// mutating the global process environment from a safe API.
    pub(crate) fn create_native_service(
        options: &ConfigModuleOptions,
    ) -> Result<ConfigService, ConfigModuleError> {
        let paths = Self::env_file_paths(options.env_file_path.as_ref())?;
        let (raw, files) = Self::load_native_env_files(options, &paths)?;
        let (env_config, validation_performed) =
            Self::validate_input(options, Self::validation_input(options, files.clone()))?;
        Self::finish_native_service(options, paths, raw, files, env_config, validation_performed)
    }

    pub(crate) async fn create_native_service_async<F, Fut>(
        options: &ConfigModuleOptions,
        validate: F,
    ) -> Result<ConfigService, ConfigModuleError>
    where
        F: FnOnce(ConfigObject) -> Fut,
        Fut: Future<Output = Result<ConfigObject, ConfigModuleError>>,
    {
        if options.validate.is_some()
            || options.validation_schema.is_some()
            || options.validation_schema_adapter.is_some()
        {
            return Err(ConfigModuleError::Validation(
                "provide one validator: async callback or synchronous options".to_string(),
            ));
        }
        let paths = Self::env_file_paths(options.env_file_path.as_ref())?;
        let (raw, files) = Self::load_native_env_files(options, &paths)?;
        let input = Self::validation_input(options, files.clone());
        let env_config = validate(input).await?;
        Self::finish_native_service(options, paths, raw, files, env_config, true)
    }

    fn finish_native_service(
        options: &ConfigModuleOptions,
        env_file_paths: Vec<PathBuf>,
        raw: types::ConfigObject,
        files: ConfigObject,
        env_config: ConfigObject,
        validation_performed: bool,
    ) -> Result<ConfigService, ConfigModuleError> {
        let replace_empty = options.expand_variables;
        let mut native = ResolvedConfigModule {
            env_file_paths,
            env_config,
            validation_performed,
            loaded_config: Value::Object(Map::new()),
        };
        let assignments = if native.validation_performed {
            &native.env_config
        } else {
            &files
        };
        let mut overlay: ConfigObject = assignments
            .iter()
            .filter_map(|(key, value)| {
                env_value_to_string(value).map(|value| (key.clone(), Value::String(value)))
            })
            .collect();
        // These are the bootstrap assignments NestJS would make to process.env.
        overlay.retain(|key, _| {
            options.override_existing
                || env::var_os(key).is_none_or(|seen| replace_empty && seen.is_empty())
        });
        let validates_predefined =
            !options.ignore_env_vars && options.validate_predefined != Some(false);

        if native.validation_performed {
            let validated = &mut native.env_config;
            validated.retain(|key, _| {
                validates_predefined
                    || options.override_existing
                    || options.skip_process_env
                    || env::var_os(key).is_none_or(|seen| replace_empty && seen.is_empty())
                    || files
                        .get(key)
                        .and_then(Value::as_str)
                        .is_some_and(|input| env::var(key).is_ok_and(|seen| seen == input))
            });
        } else {
            // The .env layer is only the values Node would have assigned at
            // bootstrap; never turn predefined env into frozen internal config.
            native.env_config.clear();
        }
        let mut service = Self::config_service_from_resolved(options, &native)?;
        service.set_process_overlay(overlay, options.override_existing, replace_empty);
        let expansion_base = options
            .expand_variable_options
            .as_ref()
            .and_then(|options| options.process_env.clone())
            .map(|mut env| {
                if options.expand_variables {
                    env.extend(files.iter().filter_map(|(key, value)| {
                        env_value_to_string(value).map(|value| (key.clone(), value))
                    }));
                }
                env
            });
        service.set_native_file_config(raw, options.override_existing, expansion_base);
        ENV_VARIABLES_LOADED.store(true, Ordering::SeqCst);
        Ok(service)
    }

    fn load_native_env_files(
        options: &ConfigModuleOptions,
        paths: &[PathBuf],
    ) -> Result<(types::ConfigObject, ConfigObject), ConfigModuleError> {
        use indexmap::IndexMap;

        let mut files = IndexMap::new();
        if options.ignore_env_file {
            return Ok((IndexMap::new(), ConfigObject::new()));
        }
        for path in paths {
            let bytes = match fs::read(path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(source) => {
                    return Err(ConfigModuleError::EnvFileRead {
                        path: path.clone(),
                        source,
                    });
                }
            };
            let parsed = match options.parser.as_ref() {
                Some(parser) => parser(&bytes),
                None => parse_dotenv_literals(&bytes)
                    .into_iter()
                    .map(|(key, value)| (key, Value::String(value)))
                    .collect(),
            };
            for (key, value) in parsed {
                if key == "__proto__" || files.contains_key(&key) {
                    continue;
                }
                if value.as_str().is_some_and(|value| value.contains('\0')) {
                    return Err(ConfigModuleError::EnvNul {
                        path: path.clone(),
                        key,
                    });
                }
                files.insert(key, value);
            }
        }
        let raw = files.clone();
        if options.expand_variables {
            let candidates = files
                .iter()
                .filter_map(|(key, value)| {
                    env_value_to_string(value).map(|value| (key.clone(), value))
                })
                .collect::<EnvMap>();
            let mut expand = options.expand_variable_options.clone().unwrap_or_default();
            let target = expand.process_env.get_or_insert_with(|| {
                env::vars_os()
                    .filter_map(|(key, value)| {
                        Some((key.into_string().ok()?, value.into_string().ok()?))
                    })
                    .collect()
            });
            if options.override_existing {
                for key in candidates.keys() {
                    target.remove(key);
                }
            }
            for (key, value) in expand_variables_with_options(&candidates, expand)? {
                files.insert(key, Value::String(value));
            }
        }
        Ok((raw, files.into_iter().collect()))
    }

    fn config_service_from_resolved(
        options: &ConfigModuleOptions,
        resolved: &ResolvedConfigModule,
    ) -> Result<ConfigService, ConfigModuleError> {
        let mut internal = Value::Object(Map::new());
        if !resolved.env_config.is_empty() {
            if resolved.validation_performed {
                set_path(
                    &mut internal,
                    VALIDATED_ENV_PROPNAME,
                    Value::Object(resolved.env_config.clone()),
                );
            } else if options.skip_process_env {
                let host = internal.as_object_mut().expect("internal config is object");
                host.extend(resolved.env_config.clone());
            }
        }
        if let Value::Object(loaded) = resolved.loaded_config.clone() {
            let host = internal.as_object_mut().expect("internal config is object");
            host.extend(loaded);
        }

        let mut service = ConfigService::new(internal);
        service.set_cache_enabled(options.cache);
        service.set_skip_process_env(options.skip_process_env);
        service.set_env_file_paths(resolved.env_file_paths.clone());
        if let Some(parser) = &options.parser {
            service.set_types_parser(parser.clone());
        } else {
            service.set_utils_parser(get_default_parser());
        }
        Ok(service)
    }

    fn dynamic_module_from_resolved(
        options: &ConfigModuleOptions,
        resolved: &ResolvedConfigModule,
    ) -> DynamicModule {
        let mut providers: Vec<ProviderDefinition> = options
            .load
            .iter()
            .map(|registration| ProviderDefinition::factory(registration.token.clone()))
            .collect();
        let config_provider_tokens: Vec<String> = providers
            .iter()
            .map(|provider| provider.provide.clone())
            .collect();

        let mut inject = vec![CONFIGURATION_SERVICE_TOKEN.to_string()];
        inject.extend(config_provider_tokens.iter().cloned());
        providers.push(ProviderDefinition::factory_with_inject(
            "ConfigService",
            inject,
        ));

        if !resolved.env_config.is_empty() {
            providers.push(ProviderDefinition::factory_with_inject(
                VALIDATED_ENV_LOADER,
                vec![CONFIGURATION_TOKEN.to_string()],
            ));
        }

        if !config_provider_tokens.is_empty() {
            let mut loader_inject = vec![CONFIGURATION_TOKEN.to_string()];
            loader_inject.extend(config_provider_tokens.iter().cloned());
            providers.push(ProviderDefinition::factory_with_inject(
                CONFIGURATION_LOADER,
                loader_inject,
            ));
        }

        let mut exports = vec!["ConfigService".to_string()];
        exports.extend(config_provider_tokens);

        DynamicModule {
            module: "ConfigModule",
            global: options.is_global,
            imports: vec![ModuleImport::Module("ConfigHostModule")],
            providers,
            exports,
        }
    }

    /// Mirrors upstream `mergePartial(host, item, provider)` using the Rust
    /// registration token as the partial configuration key.
    pub fn merge_partial_value(
        host: &mut Value,
        item: Value,
        token: Option<&str>,
    ) -> Option<Value> {
        merge_config_object(host, item, token)
    }

    /// Registers a partial configuration factory.
    ///
    /// Rust equivalent of upstream `ConfigModule.forFeature(config)`, returning
    /// provider/export metadata instead of relying on Nest decorators.
    #[must_use]
    pub fn for_feature(config: ConfigFactoryRegistration) -> DynamicModule {
        let config_provider = ProviderDefinition::factory(config.token.clone());
        DynamicModule {
            module: "ConfigModule",
            global: false,
            imports: Vec::new(),
            providers: vec![
                config_provider.clone(),
                ProviderDefinition::factory_with_inject(
                    "ConfigService",
                    vec![
                        CONFIGURATION_SERVICE_TOKEN.to_string(),
                        config_provider.provide.clone(),
                    ],
                ),
                ProviderDefinition::factory_with_inject(
                    CONFIGURATION_LOADER,
                    vec![
                        CONFIGURATION_TOKEN.to_string(),
                        config_provider.provide.clone(),
                    ],
                ),
            ],
            exports: vec!["ConfigService".to_string(), config_provider.provide],
        }
    }

    fn env_file_paths(
        env_file_path: Option<&EnvFilePath>,
    ) -> Result<Vec<PathBuf>, ConfigModuleError> {
        Ok(match env_file_path {
            Some(path) => path.clone().into_paths(),
            None => vec![
                env::current_dir()
                    .map_err(|source| ConfigModuleError::EnvFileRead {
                        path: PathBuf::from("."),
                        source,
                    })?
                    .join(".env"),
            ],
        })
    }

    fn load_env_file(
        paths: &[PathBuf],
        parser: Option<&TypesParser>,
        expand_variables: bool,
        expand_options: Option<ExpandOptions>,
    ) -> Result<ConfigObject, ConfigModuleError> {
        let mut config = ConfigObject::new();
        for path in paths {
            if path.exists() {
                if expand_variables && parser.is_none() {
                    let mut env_map = parse_raw_env_map(path)?;
                    let previous = config
                        .iter()
                        .filter_map(|(key, value)| {
                            env_value_to_string(value).map(|value| (key.clone(), value))
                        })
                        .collect::<EnvMap>();
                    env_map.extend(previous);
                    config = env_map_to_config_object(expand_variables_with_options(
                        &env_map,
                        expand_options.clone().unwrap_or_default(),
                    )?);
                } else {
                    let parsed = parse_env_file(path, parser)?;
                    config = merge_env_maps(parsed, config);
                    if expand_variables {
                        config = expand_config_object(config, expand_options.clone())?;
                    }
                }
            }
        }
        Ok(config)
    }

    fn process_env_object() -> ConfigObject {
        env::vars_os()
            .filter_map(|(key, value)| {
                Some((
                    key.into_string().ok()?,
                    Value::String(value.into_string().ok()?),
                ))
            })
            .collect()
    }

    fn assign_variables_to_process(config: &ConfigObject, override_existing: bool) {
        for (key, value) in config {
            if !override_existing && env::var_os(key).is_some() {
                continue;
            }

            let Some(value) = env_value_to_string(value) else {
                continue;
            };

            // Rust 2024 marks process environment mutation as unsafe because it
            // is process-global. This mirrors upstream bootstrap behavior and is
            // only used during `for_root` construction.
            unsafe {
                env::set_var(key, value);
            }
        }
    }
}

impl From<interfaces::EnvFilePath> for EnvFilePath {
    fn from(value: interfaces::EnvFilePath) -> Self {
        match value {
            interfaces::EnvFilePath::Single(path) => Self::Single(PathBuf::from(path)),
            interfaces::EnvFilePath::Multiple(paths) => {
                Self::Multiple(paths.into_iter().map(PathBuf::from).collect())
            }
        }
    }
}

impl From<interfaces::ConfigModuleOptions> for ConfigModuleOptions {
    fn from(value: interfaces::ConfigModuleOptions) -> Self {
        let validation_options = value.effective_schema_validation_options();
        Self {
            cache: value.cache.unwrap_or(false),
            is_global: value.is_global.unwrap_or(false),
            ignore_env_file: value.ignore_env_file.unwrap_or(false),
            ignore_env_vars: value.ignore_env_vars.unwrap_or(false),
            env_file_path: value.env_file_path.map(Into::into),
            validate_predefined: value.validate_predefined,
            skip_process_env: value.skip_process_env.unwrap_or(false),
            load: value
                .load
                .into_iter()
                .enumerate()
                .map(|(index, factory)| {
                    ConfigFactoryRegistration::new(format!("factory_{index}"), move || {
                        map_from_types_object(factory())
                    })
                })
                .collect(),
            expand_variables: value.expand_variables.as_ref().is_some_and(|expand| {
                !matches!(expand, interfaces::ExpandVariables::Enabled(false))
            }),
            expand_variable_options: value
                .expand_variables
                .as_ref()
                .and_then(expand_options_from_interface),
            override_existing: value.override_env.unwrap_or(false),
            parser: value.parser,
            validate: value.validate.map(|validate| {
                Box::new(move |config| {
                    Ok(map_from_types_object(validate(types_object_from_map(
                        config,
                    ))))
                }) as Box<ValidateConfigFn>
            }),
            validation_schema: value.validation_schema,
            validation_schema_adapter: value.validation_schema_adapter,
            validation_options: Some(validation_options),
        }
    }
}

impl From<ValidationError> for ConfigModuleError {
    fn from(value: ValidationError) -> Self {
        Self::Validation(value.to_string())
    }
}

fn parse_env_file(
    path: &Path,
    parser: Option<&TypesParser>,
) -> Result<ConfigObject, ConfigModuleError> {
    let bytes = fs::read(path).map_err(|source| ConfigModuleError::EnvFileRead {
        path: path.to_path_buf(),
        source,
    })?;
    match parser {
        Some(parser) => Ok(map_from_types_object(parser(&bytes))),
        None => get_default_parser()(&bytes)
            .map(env_map_to_config_object)
            .map_err(|source| ConfigModuleError::EnvFileParse {
                path: path.to_path_buf(),
                source,
            }),
    }
}

// Parse the dotenv grammar without shell-style substitution. NestJS only
// enables interpolation at the module layer, after reading all files.
fn parse_dotenv_literals(bytes: &[u8]) -> EnvMap {
    static ENTRY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r#"(?m)^[\t ]*(?:export[\t ]+)?([A-Za-z0-9_.-]+)(?:[\t ]*=[\t ]*|:[\t ]+)(?:('(?:\\'|[^'])*'|"(?:\\"|[^"])*"|`(?:\\`|[^`])*`|[^#\n]*))?[\t ]*(?:#[^\n]*)?$"#,
        ).expect("dotenv entry pattern is valid")
    });
    let decoded = String::from_utf8_lossy(bytes);
    let decoded = decoded
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut values = EnvMap::new();
    for entry in ENTRY.captures_iter(&decoded) {
        let key = entry[1].to_owned();
        let literal = entry.get(2).map_or("", |value| value.as_str().trim());
        let value = match literal.as_bytes() {
            [quote @ (b'\'' | b'"' | b'`'), .., last] if quote == last => {
                let unquoted = &literal[1..literal.len() - 1];
                if *quote == b'"' {
                    unquoted.replace(r"\n", "\n").replace(r"\r", "\r")
                } else {
                    unquoted.to_owned()
                }
            }
            _ => literal.to_owned(),
        };
        values.insert(key, value);
    }
    values
}

fn parse_raw_env_map(path: &Path) -> Result<EnvMap, ConfigModuleError> {
    let content = fs::read_to_string(path).map_err(|source| ConfigModuleError::EnvFileRead {
        path: path.to_path_buf(),
        source,
    })?;
    let mut parsed = EnvMap::new();

    for line in content.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        parsed.insert(
            key.trim().to_string(),
            unquote_raw_env_value(value.trim()).to_string(),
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

fn merge_env_maps(mut left: ConfigObject, right: ConfigObject) -> ConfigObject {
    left.extend(right);
    left
}

fn env_map_to_config_object(env_map: EnvMap) -> ConfigObject {
    env_map
        .into_iter()
        .map(|(key, value)| (key, Value::String(value)))
        .collect()
}

fn expand_config_object(
    config: ConfigObject,
    expand_options: Option<ExpandOptions>,
) -> Result<ConfigObject, ConfigModuleError> {
    let env_map = config
        .iter()
        .filter_map(|(key, value)| env_value_to_string(value).map(|value| (key.clone(), value)))
        .collect();
    let expanded = expand_variables_with_options(&env_map, expand_options.unwrap_or_default())?;

    let mut config = config;
    for (key, value) in expanded {
        config.insert(key, Value::String(value));
    }
    Ok(config)
}

fn map_from_types_object(object: types::ConfigObject) -> ConfigObject {
    object.into_iter().collect()
}

fn types_object_from_map(object: ConfigObject) -> types::ConfigObject {
    object.into_iter().collect()
}

fn expand_options_from_interface(expand: &interfaces::ExpandVariables) -> Option<ExpandOptions> {
    let interfaces::ExpandVariables::Options(value) = expand else {
        return None;
    };

    let process_env = value.get("processEnv")?.as_object().map(|object| {
        object
            .iter()
            .filter_map(|(key, value)| env_value_to_string(value).map(|value| (key.clone(), value)))
            .collect()
    });

    Some(ExpandOptions { process_env })
}

fn merge_objects(mut left: ConfigObject, right: ConfigObject) -> ConfigObject {
    left.extend(right);
    left
}

fn env_value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::interfaces::ValidationResult;
    use serde_json::json;
    use std::{
        future::{Future, ready},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        task::{Context, Poll, Wake, Waker},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEST_ID: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn load_env_file_uses_upstream_priority_and_expansion() {
        let first = temp_env_path("first");
        let second = temp_env_path("second");
        fs::write(&first, "HOST=first.test\nURL=https://${HOST}\n").unwrap();
        fs::write(&second, "HOST=second.test\nPORT=3000\n").unwrap();

        let options = ConfigModuleOptions {
            ignore_env_vars: true,
            env_file_path: Some(EnvFilePath::Multiple(vec![first.clone(), second.clone()])),
            expand_variables: true,
            expand_variable_options: Some(ExpandOptions {
                process_env: Some(Default::default()),
            }),
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();

        assert_eq!(resolved.env_config.get("HOST"), Some(&json!("first.test")));
        assert_eq!(
            resolved.env_config.get("URL"),
            Some(&json!("https://first.test"))
        );
        assert_eq!(resolved.env_config.get("PORT"), Some(&json!("3000")));

        let _ = fs::remove_file(first);
        let _ = fs::remove_file(second);
    }

    #[test]
    fn load_factories_execute_in_order_and_merge_by_registration_token() {
        let calls = Arc::new(AtomicUsize::new(0));
        let first_calls = Arc::clone(&calls);
        let second_calls = Arc::clone(&calls);
        let options = ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            load: vec![
                ConfigFactoryRegistration::new("database", move || {
                    assert_eq!(first_calls.fetch_add(1, Ordering::SeqCst), 0);
                    Map::from_iter([("host".to_string(), json!("first"))])
                }),
                ConfigFactoryRegistration::new("database", move || {
                    assert_eq!(second_calls.fetch_add(1, Ordering::SeqCst), 1);
                    Map::from_iter([("host".to_string(), json!("second"))])
                }),
            ],
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            crate::settings::utils::get_path(&resolved.loaded_config, "database.host"),
            Some(&json!("second"))
        );
    }

    #[test]
    fn pre_resolved_load_registration_replays_async_result_through_sync_pipeline() {
        let registration = ConfigFactoryRegistration::from_resolved(
            "remote",
            Map::from_iter([("endpoint".to_string(), json!("https://config.test"))]),
        );
        let options = ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            load: vec![registration],
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();

        assert_eq!(
            crate::settings::utils::get_path(&resolved.loaded_config, "remote.endpoint"),
            Some(&json!("https://config.test"))
        );
    }

    #[test]
    fn async_load_future_helper_is_executor_agnostic_before_for_root() {
        let registration = expect_ready(ConfigFactoryRegistration::from_async_factory(
            "async_remote",
            || ready(Map::from_iter([("enabled".to_string(), json!(true))])),
        ));
        let options = ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            load: vec![registration],
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();

        assert_eq!(
            crate::settings::utils::get_path(&resolved.loaded_config, "async_remote.enabled"),
            Some(&json!(true))
        );
    }

    #[test]
    fn fallible_async_load_future_surfaces_validation_error_before_registration() {
        let result = expect_ready(ConfigFactoryRegistration::try_from_async_factory(
            "async_remote",
            || {
                ready(Err(ConfigModuleError::Validation(
                    "remote config rejected".to_string(),
                )))
            },
        ));

        let Err(error) = result else {
            panic!("expected fallible async registration to return an error");
        };

        assert!(matches!(
            error,
            ConfigModuleError::Validation(message) if message == "remote config rejected"
        ));
    }

    #[test]
    fn create_config_service_applies_cache_and_skip_process_env_bridge() {
        let options = ConfigModuleOptions {
            cache: true,
            skip_process_env: true,
            ignore_env_file: true,
            ignore_env_vars: true,
            load: vec![ConfigFactoryRegistration::new("feature", || {
                Map::from_iter([("enabled".to_string(), json!(true))])
            })],
            ..Default::default()
        };

        let service = ConfigModule::create_config_service(&options).unwrap();

        assert!(service.is_cache_enabled());
        assert!(service.skip_process_env());
    }

    #[test]
    fn validation_callback_can_transform_env_config() {
        let options = ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            validate: Some(Box::new(|mut config| {
                config.insert("validated".to_string(), json!(true));
                Ok(config)
            })),
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();

        assert_eq!(resolved.env_config.get("validated"), Some(&json!(true)));
    }

    #[test]
    fn validation_schema_adapter_uses_default_options_and_errors() {
        let adapter: ValidationSchema = Arc::new(
            |mut config: types::ConfigObject,
             options: &SchemaValidationOptions|
             -> ValidationResult {
                config.insert("allowUnknown".to_string(), json!(options.allow_unknown));
                config.insert("abortEarly".to_string(), json!(options.abort_early));
                Ok(config)
            },
        );
        let options = ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            validation_schema_adapter: Some(adapter),
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();

        assert_eq!(resolved.env_config.get("allowUnknown"), Some(&json!(true)));
        assert_eq!(resolved.env_config.get("abortEarly"), Some(&json!(false)));

        let failing_adapter: ValidationSchema =
            Arc::new(|_: types::ConfigObject, _: &SchemaValidationOptions| {
                Err(ValidationError::new("PORT is required"))
            });
        let failing_options = ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            validation_schema_adapter: Some(failing_adapter),
            ..Default::default()
        };

        assert!(matches!(
            ConfigModule::resolve_root_configuration(&failing_options),
            Err(ConfigModuleError::Validation(message)) if message == "PORT is required"
        ));
    }

    #[test]
    fn raw_validation_schema_validates_and_applies_defaults() {
        let options = ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            validation_schema: Some(json!({
                "properties": {
                    "HOST": { "type": "string", "required": true, "default": "localhost" },
                    "PORT": { "type": "number", "default": 3000 }
                }
            })),
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();

        assert_eq!(resolved.env_config.get("HOST"), Some(&json!("localhost")));
        assert_eq!(resolved.env_config.get("PORT"), Some(&json!(3000)));
    }

    #[test]
    fn raw_validation_schema_reports_schema_failures() {
        let path = temp_env_path("raw_schema_failure");
        fs::write(&path, "PORT=not-a-number\nEXTRA=value\n").unwrap();
        let options = ConfigModuleOptions {
            ignore_env_vars: true,
            env_file_path: Some(EnvFilePath::Single(path.clone())),
            validation_schema: Some(json!({
                "properties": {
                    "PORT": { "type": "number", "required": true },
                    "HOST": { "type": "string", "required": true }
                }
            })),
            validation_options: Some(SchemaValidationOptions {
                allow_unknown: false,
                abort_early: false,
                raw: None,
            }),
            ..Default::default()
        };

        let error = ConfigModule::resolve_root_configuration(&options).unwrap_err();
        let ConfigModuleError::Validation(message) = error else {
            panic!("expected validation error");
        };

        assert!(message.contains("\"EXTRA\" is not allowed"));
        assert!(message.contains("\"PORT\" must be a number"));
        assert!(message.contains("\"HOST\" is required"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn raw_validation_schema_defaults_allow_unknown_and_abort_late() {
        let path = temp_env_path("raw_schema_defaults");
        fs::write(&path, "PORT=not-a-number\nEXTRA=value\n").unwrap();
        let options = ConfigModuleOptions {
            ignore_env_vars: true,
            env_file_path: Some(EnvFilePath::Single(path.clone())),
            validation_schema: Some(json!({
                "properties": {
                    "PORT": "number",
                    "HOST": { "type": "string", "required": true }
                }
            })),
            ..Default::default()
        };

        let error = ConfigModule::resolve_root_configuration(&options).unwrap_err();
        let ConfigModuleError::Validation(message) = error else {
            panic!("expected validation error");
        };

        assert!(!message.contains("\"EXTRA\" is not allowed"));
        assert!(message.contains("\"PORT\" must be a number"));
        assert!(message.contains("\"HOST\" is required"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn parser_option_is_used_for_root_loading_and_config_service() {
        let path = temp_env_path("custom_parser");
        fs::write(&path, "ignored by parser").unwrap();
        let parser: TypesParser = Arc::new(|_| {
            types::ConfigObject::from([
                ("HOST".to_string(), json!("custom.test")),
                ("URL".to_string(), json!("https://${HOST}")),
            ])
        });
        let options = ConfigModuleOptions {
            ignore_env_vars: true,
            env_file_path: Some(EnvFilePath::Single(path.clone())),
            expand_variables: true,
            expand_variable_options: Some(ExpandOptions {
                process_env: Some(Default::default()),
            }),
            parser: Some(parser),
            ..Default::default()
        };

        let resolved = ConfigModule::resolve_root_configuration(&options).unwrap();
        let mut service = ConfigModule::create_config_service(&options).unwrap();

        assert_eq!(resolved.env_config.get("HOST"), Some(&json!("custom.test")));
        assert_eq!(
            resolved.env_config.get("URL"),
            Some(&json!("https://custom.test"))
        );
        assert_eq!(service.get("HOST"), Some(json!("custom.test")));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn interface_options_convert_to_runtime_defaults_and_schema_adapter() {
        let adapter: ValidationSchema = Arc::new(
            |mut config: types::ConfigObject,
             options: &SchemaValidationOptions|
             -> ValidationResult {
                config.insert("allowUnknown".to_string(), json!(options.allow_unknown));
                Ok(config)
            },
        );
        let interface_options = interfaces::ConfigModuleOptions::new()
            .with_env_file_path(vec![".env.local", ".env"])
            .with_validation_schema_adapter(adapter);
        let runtime_options = ConfigModuleOptions::from(interface_options);

        assert!(!runtime_options.cache);
        assert!(!runtime_options.is_global);
        assert_eq!(
            runtime_options.env_file_path,
            Some(EnvFilePath::Multiple(vec![
                PathBuf::from(".env.local"),
                PathBuf::from(".env")
            ]))
        );
        assert!(runtime_options.validation_schema_adapter.is_some());
        assert_eq!(
            runtime_options.validation_options,
            Some(SchemaValidationOptions::default())
        );
    }

    fn temp_env_path(name: &str) -> PathBuf {
        let unique = TEST_ID.fetch_add(1, Ordering::SeqCst);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("nestrs_config_module_{name}_{nanos}_{unique}.env"))
    }

    struct NoopWake;

    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }

    fn expect_ready<F>(future: F) -> F::Output
    where
        F: Future,
    {
        let waker = Waker::from(Arc::new(NoopWake));
        let mut context = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);

        match Future::poll(future.as_mut(), &mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("test future should be ready without an executor"),
        }
    }
}
