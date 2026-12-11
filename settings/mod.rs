//! Rust port of `@nestjs/config`.
//!
//! Source baseline: `nestjs-config-upstream` commit
//! `0a87de1834f2ebd68b9a3ebaa73524e369a233a9`.
//!
//! Upstream NestJS uses decorators, reflection metadata, provider tokens, and a
//! runtime dependency-injection container. This crate keeps the source concepts
//! traceable, but exposes Rust-native structs, enums, closures, and explicit
//! metadata descriptors instead of decorators, reflection, or runtime DI.

pub mod conditional_module;
pub mod config_constants;
pub mod config_host_module;
pub mod config_module;
pub mod config_service;
pub mod interfaces;
pub mod types;
pub mod utils;

pub use conditional_module::{
    Condition, ConditionalModule, ConditionalModuleOptions, ConditionalModuleTimeout,
};
pub use config_constants::*;
pub use config_host_module::ConfigHostModule;
pub use config_module::{
    ConfigFactoryRegistration, ConfigModule, ConfigModuleError, ConfigModuleOptions, ConfigObject,
    DynamicModule, EnvFilePath, ModuleImport, ProviderDefinition, ProviderKind,
    ResolvedConfigModule,
};
pub use config_service::{
    ConfigChangeEvent, ConfigError, ConfigMap, ConfigService, Parser as ConfigServiceParser,
};
pub use interfaces::{
    ConfigChangeEvent as InterfaceConfigChangeEvent, ConfigFactory,
    ConfigModuleOptions as InterfaceConfigModuleOptions, ConfigValidator,
    EnvFilePath as InterfaceEnvFilePath, ExpandVariables, JsonSchemaProperty, JsonSchemaValueType,
    JsonValidationSchema, SchemaValidationOptions, ValidateFn, ValidationError, ValidationResult,
    ValidationSchema,
};
pub use types::{
    ConfigFactoryReturnValue, ConfigKey, ConfigObject as TypesConfigObject, ConfigType,
    NoInferType, Parser as TypesParser, Path, PathValue, PathValueExt, SymbolKey, config_object,
    config_token,
};
pub use utils::{
    ConfigAsProviderDescriptor, ConfigProviderDescriptor, EnvMap, ExpandError, ExpandOptions,
    Parser as DotenvParser, RegisteredConfigFactory, create_config_provider,
    create_config_provider_with_metadata, create_registered_config_provider, expand_variables,
    expand_variables_with_options, get_config_token, get_default_parser, get_path,
    get_registration_key, get_registration_token, has_path, merge_config_object, parse_dotenv,
    register_as, set_path,
};
