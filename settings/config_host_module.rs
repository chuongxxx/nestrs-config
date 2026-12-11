//! Port scaffold for upstream `lib/config-host.module.ts`.
//!
//! This file intentionally keeps only module/provider metadata. The real
//! service implementation is expected to be merged with the `ConfigService`
//! worker once that surface lands.
//!
//! Nest's upstream module is decorated with `@Global()`/`@Module()` and wired by
//! runtime DI. The Rust port records equivalent provider/export metadata
//! explicitly; no decorators, reflection, or runtime container are required.

use crate::settings::config_module::{DynamicModule, ProviderDefinition};

/// Upstream injection token: `CONFIGURATION_SERVICE_TOKEN`.
pub const CONFIGURATION_SERVICE_TOKEN: &str = "CONFIG_SERVICE";

/// Upstream injection token: `CONFIGURATION_TOKEN`.
pub const CONFIGURATION_TOKEN: &str = "CONFIGURATION_TOKEN";

/// Metadata representation of Nest's global `ConfigHostModule`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConfigHostModule;

impl ConfigHostModule {
    /// Builds the provider/export metadata equivalent of the upstream module.
    #[must_use]
    pub fn definition() -> DynamicModule {
        DynamicModule {
            module: "ConfigHostModule",
            global: true,
            imports: Vec::new(),
            providers: vec![
                ProviderDefinition::factory(CONFIGURATION_TOKEN),
                ProviderDefinition::class(CONFIGURATION_SERVICE_TOKEN, "ConfigService"),
            ],
            exports: vec![
                CONFIGURATION_TOKEN.to_string(),
                CONFIGURATION_SERVICE_TOKEN.to_string(),
            ],
        }
    }
}
