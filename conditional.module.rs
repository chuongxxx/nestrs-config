use crate::{ConfigService, ModuleDefinition, settings::Condition};
use nest_core::interfaces::module_definition_interface::ModuleMetadata;

/// Selects a native NestRS import using the root's initialized environment.
#[derive(Default)]
pub struct ConditionalModule;

impl ConditionalModule {
    /// Return the original module when the condition passes, or an empty
    /// module otherwise. The root configuration is explicit, so separate
    /// applications do not depend on a shared global readiness flag.
    ///
    /// A string condition is false only when that environment value is
    /// "false" (case-insensitive). A predicate sees the effective environment
    /// the specified root loaded, including bootstrap dotenv assignments.
    pub fn register_when(
        module: ModuleDefinition,
        condition: impl Into<Condition>,
        root: &ConfigService,
    ) -> ModuleDefinition {
        let environment = root.projected_environment();
        let enabled = match condition.into() {
            Condition::EnvKey(key) => environment
                .iter()
                .find(|(name, _)| name == &key)
                .is_none_or(|(_, value)| !value.eq_ignore_ascii_case("false")),
            Condition::Predicate(predicate) => predicate(&environment),
        };
        if enabled {
            module
        } else {
            ModuleDefinition::static_module(ModuleMetadata::new::<Self>("ConditionalModule"))
        }
    }
}
