use nest_config::{
    ConfigModule, ConfigModuleOptions, ConfigService, ModuleDefinition, register_as,
};
use nest_core::{
    Injectable, Module, NestFactory, NestFactoryOptions,
    injector::instance_wrapper::InjectionToken,
    interfaces::{ModuleMetadata, NativeModule},
};
use serde_json::json;
use std::sync::Arc;

struct Reader {
    config: Arc<ConfigService>,
}
#[Injectable]
impl Reader {
    fn new(config: Arc<ConfigService>) -> Self {
        Self { config }
    }
}

#[Module(imports = [ConfigModule], providers = [Reader])]
#[derive(Default)]
struct FeatureModule;

#[derive(Default)]
struct AppModule;

fn reader(app: &nest_core::NestApplicationContext) -> Arc<Reader> {
    app.get(&InjectionToken::of::<Reader>(), None)
        .unwrap()
        .one()
        .unwrap()
        .downcast::<Reader>()
        .unwrap()
}

#[tokio::test]
async fn static_import_creates_an_app_local_service_without_loading_root_options() {
    let defs = FeatureModule::definition();
    let a = NestFactory::createApplicationContext(&defs, NestFactoryOptions::embedded())
        .await
        .unwrap();
    let b = NestFactory::createApplicationContext(&defs, NestFactoryOptions::embedded())
        .await
        .unwrap();
    let config = reader(&a).config.clone();
    config.set("STATIC_CONFIG_TEST", json!("one")).unwrap();
    assert_eq!(config.get("STATIC_CONFIG_TEST"), Some(json!("one")));
    assert!(!Arc::ptr_eq(&config, &reader(&b).config));
    assert_eq!(reader(&b).config.get("STATIC_CONFIG_TEST"), None);
    a.close(None).await.unwrap();
    b.close(None).await.unwrap();
}

#[tokio::test]
async fn static_feature_import_uses_exact_configured_root_even_if_not_global() {
    let (root, config) = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        skip_process_env: true,
        load: vec![register_as("example", || {
            json!({"enabled": true}).as_object().unwrap().clone()
        })],
        ..Default::default()
    })
    .unwrap();
    let mut app = ModuleMetadata::new::<AppModule>("AppModule");
    app.imports = vec![FeatureModule::definition(), root];
    let app = NestFactory::createApplicationContext(
        &ModuleDefinition::static_module(app),
        NestFactoryOptions::embedded(),
    )
    .await
    .unwrap();
    let view = reader(&app);
    assert!(Arc::ptr_eq(&view.config, &config));
    assert_eq!(view.config.get("example.enabled"), Some(json!(true)));
    app.close(None).await.unwrap();
}

#[tokio::test]
async fn static_feature_import_rejects_ambiguous_configured_roots() {
    let (a, _) = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        ..Default::default()
    })
    .unwrap();
    let (b, _) = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        ..Default::default()
    })
    .unwrap();
    let mut root = ModuleMetadata::new::<AppModule>("AppModule");
    root.imports = vec![FeatureModule::definition(), a, b];
    let result = NestFactory::createApplicationContext(
        &ModuleDefinition::static_module(root),
        NestFactoryOptions::embedded(),
    )
    .await;
    let Err(error) = result else {
        panic!("multiple root configurations must not pick one arbitrarily");
    };
    assert!(error.contains("multiple configured roots"), "{error}");
}
