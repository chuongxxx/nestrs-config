use nest_config::settings::{
    ConditionalModule, ConfigFactoryRegistration, ConfigHostModule, ConfigModule,
    ConfigModuleOptions, DynamicModule, EnvFilePath,
};
use serde_json::{Map, Value};

#[test]
fn for_root_constructs_default_dynamic_module() {
    let module = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        ..Default::default()
    })
    .expect("default root module should build");

    assert_eq!(module.module, "ConfigModule");
    assert!(!module.global);
    assert_eq!(module.imports.len(), 1);
    assert!(module.exports.contains(&"ConfigService".to_string()));
    assert!(ConfigModule::env_variables_loaded());
}

#[test]
fn for_root_accepts_options_and_load_registrations() {
    let module = ConfigModule::for_root(ConfigModuleOptions {
        is_global: true,
        ignore_env_file: true,
        ignore_env_vars: true,
        env_file_path: Some(EnvFilePath::from(".env.test")),
        load: vec![ConfigFactoryRegistration::new("database", || {
            let mut config = Map::new();
            config.insert("host".to_string(), Value::String("localhost".to_string()));
            config
        })],
        ..Default::default()
    })
    .expect("root module with load registration should build");

    assert!(module.global);
    assert!(module.exports.contains(&"database".to_string()));
    assert!(
        module
            .providers
            .iter()
            .any(|provider| provider.provide == "CONFIGURATION_LOADER")
    );
}

#[test]
fn for_feature_constructs_partial_module() {
    let module = ConfigModule::for_feature(ConfigFactoryRegistration::new("feature", Map::new));

    assert_eq!(module.module, "ConfigModule");
    assert!(module.exports.contains(&"feature".to_string()));
    assert!(
        module
            .providers
            .iter()
            .any(|provider| provider.provide == "feature")
    );
}

#[test]
fn config_host_module_exposes_host_tokens() {
    let module = ConfigHostModule::definition();

    assert_eq!(module.module, "ConfigHostModule");
    assert!(module.global);
    assert!(module.exports.contains(&"CONFIGURATION_TOKEN".to_string()));
    assert!(module.exports.contains(&"CONFIG_SERVICE".to_string()));
}

#[test]
fn conditional_module_skips_when_condition_is_false() {
    let candidate = DynamicModule {
        module: "FeatureModule",
        global: false,
        imports: Vec::new(),
        providers: Vec::new(),
        exports: Vec::new(),
    };

    let module = ConditionalModule::register_when(
        candidate,
        nest_config::settings::Condition::Predicate(Box::new(|_| false)),
        None,
    );

    assert_eq!(module.module, "ConditionalModule");
    assert!(module.imports.is_empty());
    assert!(module.exports.is_empty());
}
