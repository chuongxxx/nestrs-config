use crate::{
    ConfigFactoryRegistration, ConfigModuleError, ConfigModuleOptions, ConfigObject, ConfigService,
};
use nest_core::{
    injector::{
        instance_wrapper::{DependencySpec, InjectionToken, Instance, NativeConstructor, Provider},
        module::ProviderRegistration,
        modules_container::ModulesContainer,
    },
    interfaces::module_definition_interface::{
        ModuleDefinition, ModuleMetadata, NativeModule, NativeProvider,
    },
};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub struct ConfigModule;

// Export only the private host binding globally. Public ConfigService
// visibility still follows ConfigModuleOptions::is_global for dynamic roots.
#[derive(Default)]
struct ConfigRootHostModule;
struct ConfigRootService;

impl NativeModule for ConfigModule {
    fn definition() -> ModuleDefinition {
        let mut module = ModuleMetadata::new::<Self>("ConfigModule");
        let service = InjectionToken::of::<ConfigService>();
        let binding = InjectionToken::of::<ConfigRootService>();
        let container = InjectionToken::of::<Weak<ModulesContainer>>();
        let provider = NativeProvider::new(ProviderRegistration::custom(
            service.clone(),
            "ConfigService",
            Provider::Factory { inject: vec![binding.clone(), container.clone()] },
        )).with_constructor(NativeConstructor::sync(
            vec![DependencySpec::optional(binding.clone()), DependencySpec::required(container)],
            move |args| {
                let graph = args[1].as_ref()
                    .and_then(|x| x.downcast_ref::<Weak<ModulesContainer>>())
                    .and_then(Weak::upgrade)
                    .ok_or("ConfigModule requires an active Nest application")?;
                let _guard = graph.tryGraphRead()?;
                let roots = graph.values().iter().filter(|module| {
                    module.providers().into_iter().any(|(token, _)| token == binding)
                }).count();
                if roots > 1 {
                    return Err("Bare ConfigModule has multiple configured roots; explicitly import the intended ConfigModule::for_root result".into());
                }
                match args[0].as_ref() {
                    Some(value) => {
                        let root = value.clone().downcast::<ConfigService>()
                            .map_err(|_| "ConfigModule root provider returned the wrong type")?;
                        Ok(root as Instance)
                    }
                    None if roots == 0 => Ok(Arc::new(ConfigService::default()) as Instance),
                    None => Err("ConfigModule could not resolve its configured root".into()),
                }
            },
        ));
        module.providers.push(provider);
        module.exports.push(service);
        ModuleDefinition::static_module(module)
    }
}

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
        let mut host = ModuleMetadata::new::<ConfigRootHostModule>("ConfigRootHostModule");
        host.global = true;
        let root_token = InjectionToken::of::<ConfigRootService>();
        host.providers.push(NativeProvider::value(
            root_token.clone(),
            "ConfigRootService",
            service.clone(),
        ));
        host.exports.push(root_token);
        module.imports.push(ModuleDefinition::dynamic_module(host));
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
