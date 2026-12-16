use crate::{
    ConfigFactoryRegistration, ConfigModuleError, ConfigModuleOptions, ConfigObject, ConfigService,
};
use nest_core::{
    injector::{
        instance_wrapper::{DependencySpec, InjectionToken, Instance, NativeConstructor, Provider},
        module::ProviderRegistration,
    },
    interfaces::module_definition_interface::{ModuleDefinition, ModuleMetadata, NativeProvider},
};
use std::sync::Arc;

#[derive(Default)]
pub struct ConfigModule;

impl ConfigModule {
    pub fn for_root(
        mut options: ConfigModuleOptions,
    ) -> Result<(ModuleDefinition, Arc<ConfigService>), ConfigModuleError> {
        let registrations = std::mem::take(&mut options.load);
        let service = crate::settings::ConfigModule::create_native_service(&options)?;
        Ok(Self::register_root(
            options.is_global,
            registrations,
            service,
        ))
    }

    /// Await a validator before exposing the module or evaluating load factories.
    pub async fn for_root_async<F, Fut>(
        mut options: ConfigModuleOptions,
        validate: F,
    ) -> Result<(ModuleDefinition, Arc<ConfigService>), ConfigModuleError>
    where
        F: FnOnce(ConfigObject) -> Fut,
        Fut: std::future::Future<Output = Result<ConfigObject, ConfigModuleError>>,
    {
        let registrations = std::mem::take(&mut options.load);
        let service =
            crate::settings::ConfigModule::create_native_service_async(&options, validate).await?;
        Ok(Self::register_root(
            options.is_global,
            registrations,
            service,
        ))
    }

    fn register_root(
        global: bool,
        registrations: Vec<ConfigFactoryRegistration>,
        service: crate::settings::ConfigService,
    ) -> (ModuleDefinition, Arc<ConfigService>) {
        let service = Arc::new(ConfigService::new(service));
        let token = InjectionToken::of::<ConfigService>();
        let mut module = ModuleMetadata::new::<Self>("ConfigModule");
        module.global = global;
        module.providers.push(NativeProvider::value(
            token.clone(),
            "ConfigService",
            service.clone(),
        ));
        module.exports.push(token);
        // Each root registration is evaluated once. Share the result between
        // the service namespace and the named provider exported to consumers.
        for registration in registrations {
            let partial = (registration.factory)();
            service.merge_partial(&registration.token, partial.clone());
            let name = crate::settings::get_config_token(registration.token);
            let token = InjectionToken::named(&name);
            module.providers.push(NativeProvider::value(
                token.clone(),
                &name,
                Arc::new(partial),
            ));
            module.exports.push(token);
        }
        (ModuleDefinition::dynamic_module(module), service)
    }

    /// Registers a named partial using a global root ConfigModule.
    ///
    /// Use [Self::for_feature_with_root] when the root is not global.
    pub fn for_feature(config: ConfigFactoryRegistration) -> ModuleDefinition {
        Self::feature(config, None)
    }

    /// Registers a named partial and imports the explicitly scoped root.
    pub fn for_feature_with_root(
        config: ConfigFactoryRegistration,
        root: ModuleDefinition,
    ) -> ModuleDefinition {
        Self::feature(config, Some(root))
    }

    fn feature(
        config: ConfigFactoryRegistration,
        root: Option<ModuleDefinition>,
    ) -> ModuleDefinition {
        #[derive(Default)]
        struct ConfigFeatureModule;

        let mut module = ModuleMetadata::new::<ConfigFeatureModule>("ConfigFeatureModule");
        module.imports.extend(root);
        let name = crate::settings::get_config_token(config.token.as_str());
        let token = InjectionToken::named(&name);
        let service_token = InjectionToken::of::<ConfigService>();
        let provider = NativeProvider::new(ProviderRegistration::custom(
            token.clone(),
            name,
            Provider::Factory {
                inject: vec![service_token.clone()],
            },
        ))
        .with_constructor(NativeConstructor::sync(
            vec![DependencySpec::required(service_token)],
            move |args| {
                let service = args
                    .into_iter()
                    .next()
                    .flatten()
                    .and_then(|instance| instance.downcast::<ConfigService>().ok())
                    .ok_or_else(|| {
                        "ConfigModule.for_feature requires a root ConfigService".to_string()
                    })?;
                let partial = (config.factory)();
                service.merge_partial(&config.token, partial.clone());
                Ok(Arc::new(partial) as Instance)
            },
        ));
        module.providers.push(provider);
        module.exports.push(token);
        ModuleDefinition::dynamic_module(module)
    }
}

/// Registers a namespaced factory for use in root load or feature imports.
pub fn register_as(
    name: impl Into<String>,
    factory: impl Fn() -> ConfigObject + Send + Sync + 'static,
) -> ConfigFactoryRegistration {
    ConfigFactoryRegistration::new(name, factory)
}

/// Returns the native injection token for a named configuration provider.
pub fn get_config_token(name: &str) -> InjectionToken {
    InjectionToken::named(crate::settings::get_config_token(name))
}
