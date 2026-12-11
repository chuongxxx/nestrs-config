use nest_config::settings::{
    Condition, ConditionalModule, ConfigFactoryRegistration, ConfigModule, ConfigModuleOptions,
    DynamicModule, ModuleImport,
};
use serde_json::{Map, Value};
use std::{
    env, fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

#[test]
fn for_feature_registers_partial_config_and_loader_metadata() {
    let module = ConfigModule::for_feature(ConfigFactoryRegistration::new("database", || {
        let mut config = Map::new();
        config.insert("host".to_string(), Value::String("host".to_string()));
        config
    }));

    assert_eq!(module.module, "ConfigModule");
    assert!(!module.global);
    assert!(module.exports.contains(&"ConfigService".to_string()));
    assert!(module.exports.contains(&"database".to_string()));
    assert!(module.providers.iter().any(|provider| {
        provider.provide == "CONFIGURATION_LOADER"
            && provider.inject == vec!["CONFIGURATION_TOKEN", "database"]
    }));
}

#[test]
fn conditional_module_registers_when_env_key_is_truthy() {
    let env_file = temp_env_path("conditional_truthy");
    fs::write(&env_file, "NESTRS_CONDITIONAL_FOO=true\n").unwrap();
    remove_env("NESTRS_CONDITIONAL_FOO");
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(env_file.clone().into()),
        ignore_env_vars: true,
        ..Default::default()
    })
    .unwrap();

    let conditional = ConditionalModule::register_when(
        candidate_module("FooModule"),
        "NESTRS_CONDITIONAL_FOO",
        None,
    );

    assert_eq!(conditional.module, "ConditionalModule");
    assert_eq!(conditional.exports, vec!["FooModule".to_string()]);
    assert!(matches!(
        conditional.imports.as_slice(),
        [ModuleImport::Dynamic(module)] if module.module == "FooModule"
    ));

    remove_env("NESTRS_CONDITIONAL_FOO");
    let _ = fs::remove_file(env_file);
}

#[test]
fn conditional_module_skips_when_env_key_is_false_string() {
    let env_file = temp_env_path("conditional_false");
    fs::write(&env_file, "NESTRS_CONDITIONAL_FALSE=false\n").unwrap();
    remove_env("NESTRS_CONDITIONAL_FALSE");
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(env_file.clone().into()),
        ignore_env_vars: true,
        ..Default::default()
    })
    .unwrap();

    let conditional = ConditionalModule::register_when(
        candidate_module("FooModule"),
        "NESTRS_CONDITIONAL_FALSE",
        None,
    );

    assert!(conditional.imports.is_empty());
    assert!(conditional.exports.is_empty());

    remove_env("NESTRS_CONDITIONAL_FALSE");
    let _ = fs::remove_file(env_file);
}

#[test]
fn conditional_module_accepts_custom_predicate() {
    ensure_config_loaded();
    set_env("NESTRS_CONDITIONAL_CUSTOM", "yeah!");

    let conditional = ConditionalModule::register_when(
        candidate_module("FooModule"),
        Condition::Predicate(Box::new(|env| {
            env.iter()
                .any(|(key, value)| key == "NESTRS_CONDITIONAL_CUSTOM" && value == "yeah!")
        })),
        None,
    );

    assert_eq!(conditional.exports, vec!["FooModule".to_string()]);

    remove_env("NESTRS_CONDITIONAL_CUSTOM");
}

#[test]
fn conditional_module_handles_multiple_registered_modules() {
    ensure_config_loaded();
    set_env("NESTRS_CONDITIONAL_FOO_MULTI", "true");
    set_env("NESTRS_CONDITIONAL_BAR_MULTI", "1");

    let foo = ConditionalModule::register_when(
        candidate_module("FooModule"),
        "NESTRS_CONDITIONAL_FOO_MULTI",
        None,
    );
    let bar = ConditionalModule::register_when(
        candidate_module("BarModule"),
        "NESTRS_CONDITIONAL_BAR_MULTI",
        None,
    );

    assert_eq!(foo.exports, vec!["FooModule".to_string()]);
    assert_eq!(bar.exports, vec!["BarModule".to_string()]);

    remove_env("NESTRS_CONDITIONAL_FOO_MULTI");
    remove_env("NESTRS_CONDITIONAL_BAR_MULTI");
}

fn candidate_module(name: &'static str) -> DynamicModule {
    DynamicModule {
        module: name,
        global: false,
        imports: Vec::new(),
        providers: Vec::new(),
        exports: Vec::new(),
    }
}

fn ensure_config_loaded() {
    ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        ..Default::default()
    })
    .unwrap();
}

fn temp_env_path(name: &str) -> PathBuf {
    let unique = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    env::temp_dir().join(format!("nestrs_config_{name}_{nanos}_{unique}.env"))
}

fn set_env(key: &str, value: &str) {
    unsafe {
        env::set_var(key, value);
    }
}

fn remove_env(key: &str) {
    unsafe {
        env::remove_var(key);
    }
}
