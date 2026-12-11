use crate::{ConfigModuleError, ConfigModuleOptions, ConfigService};
use nest_core::{
    injector::instance_wrapper::InjectionToken,
    interfaces::module_definition_interface::{ModuleDefinition, ModuleMetadata, NativeProvider},
};
use std::sync::Arc;

#[derive(Default)]
pub struct ConfigModule;

impl ConfigModule {
    pub fn for_root(
        options: ConfigModuleOptions,
    ) -> Result<(ModuleDefinition, Arc<ConfigService>), ConfigModuleError> {
        let global = options.is_global;
        let service = Arc::new(ConfigService::new(
            crate::settings::ConfigModule::create_config_service_snapshot(options)?,
        ));
        let token = InjectionToken::of::<ConfigService>();
        let mut module = ModuleMetadata::new::<Self>("ConfigModule");
        module.global = global;
        module.providers.push(NativeProvider::value(
            token.clone(),
            "ConfigService",
            service.clone(),
        ));
        module.exports.push(token);
        Ok((ModuleDefinition::dynamic_module(module), service))
    }
}
