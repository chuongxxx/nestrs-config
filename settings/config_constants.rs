//! Constants ported from upstream `lib/config.constants.ts`.
//!
//! Upstream constants are consumed by Nest provider metadata and reflection.
//! Rust keeps the same token/property text for traceability, but does not rely
//! on decorators, reflection metadata, or a runtime DI container.

/// Upstream `Symbol('CONFIG_SERVICE')` represented as a stable Rust token name.
pub const CONFIGURATION_SERVICE_TOKEN: &str = "CONFIG_SERVICE";

/// Upstream `CONFIGURATION_TOKEN` injection token.
pub const CONFIGURATION_TOKEN: &str = "CONFIGURATION_TOKEN";

/// Upstream `CONFIGURATION_LOADER` provider token.
pub const CONFIGURATION_LOADER: &str = "CONFIGURATION_LOADER";

/// Upstream `VALIDATED_ENV_LOADER` provider token.
pub const VALIDATED_ENV_LOADER: &str = "VALIDATED_ENV_LOADER";

/// Upstream `PARTIAL_CONFIGURATION_KEY` metadata key.
pub const PARTIAL_CONFIGURATION_KEY: &str = "PARTIAL_CONFIGURATION_KEY";

/// Upstream `PARTIAL_CONFIGURATION_PROPNAME` metadata property name.
pub const PARTIAL_CONFIGURATION_PROPNAME: &str = "KEY";

/// Upstream `VALIDATED_ENV_PROPNAME` host property name.
pub const VALIDATED_ENV_PROPNAME: &str = "_PROCESS_ENV_VALIDATED";

/// Upstream `AS_PROVIDER_METHOD_KEY` method property name.
pub const AS_PROVIDER_METHOD_KEY: &str = "asProvider";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_upstream_values() {
        assert_eq!(CONFIGURATION_SERVICE_TOKEN, "CONFIG_SERVICE");
        assert_eq!(CONFIGURATION_TOKEN, "CONFIGURATION_TOKEN");
        assert_eq!(CONFIGURATION_LOADER, "CONFIGURATION_LOADER");
        assert_eq!(VALIDATED_ENV_LOADER, "VALIDATED_ENV_LOADER");
        assert_eq!(PARTIAL_CONFIGURATION_KEY, "PARTIAL_CONFIGURATION_KEY");
        assert_eq!(PARTIAL_CONFIGURATION_PROPNAME, "KEY");
        assert_eq!(VALIDATED_ENV_PROPNAME, "_PROCESS_ENV_VALIDATED");
        assert_eq!(AS_PROVIDER_METHOD_KEY, "asProvider");
    }
}
