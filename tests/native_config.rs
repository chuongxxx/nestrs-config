use nest_config::{
    ConfigModule, ConfigModuleOptions, ConfigObject, ConfigService, ModuleDefinition,
    get_config_token, register_as,
};
use nest_core::{
    NestFactory, NestFactoryOptions, injector::instance_wrapper::InjectionToken,
    interfaces::module_definition_interface::ModuleMetadata,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Root;

fn database() -> ConfigObject {
    json!({"host":"localhost", "port":5432})
        .as_object()
        .unwrap()
        .clone()
}

async fn feature_case(global: bool) {
    let root_load_calls = Arc::new(AtomicUsize::new(0));
    let feature_calls = Arc::new(AtomicUsize::new(0));
    let calls = root_load_calls.clone();
    let (root, expected_service) = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        skip_process_env: true,
        is_global: global,
        load: vec![register_as("root_db", move || {
            calls.fetch_add(1, Ordering::SeqCst);
            database()
        })],
        ..Default::default()
    })
    .unwrap();

    let calls = feature_calls.clone();
    let registration = register_as("db", move || {
        calls.fetch_add(1, Ordering::SeqCst);
        database()
    });
    let feature = if global {
        ConfigModule::for_feature(registration)
    } else {
        ConfigModule::for_feature_with_root(registration, root.clone())
    };
    let mut module = ModuleMetadata::new::<Root>("Root");
    module.imports.extend([feature, root]);
    let app = NestFactory::createApplicationContext(
        ModuleDefinition::static_module(module),
        NestFactoryOptions::embedded(),
    )
    .await
    .unwrap();

    let service = app
        .get(&InjectionToken::of::<ConfigService>(), None)
        .unwrap()
        .one()
        .unwrap()
        .downcast::<ConfigService>()
        .unwrap();
    assert!(Arc::ptr_eq(&service, &expected_service));
    assert_eq!(service.get("db.host"), Some(json!("localhost")));
    assert_eq!(service.get_typed::<u16>("db.port").unwrap(), Some(5432));
    assert_eq!(service.get("root_db.port"), Some(json!(5432)));
    assert_eq!(service.get_or_default("missing", json!(10)), json!(10));
    for name in ["db", "root_db"] {
        let value = app
            .get(&get_config_token(name), None)
            .unwrap()
            .one()
            .unwrap()
            .downcast::<ConfigObject>()
            .unwrap();
        assert_eq!(value.get("port"), Some(&Value::from(5432)));
    }
    assert_eq!(root_load_calls.load(Ordering::SeqCst), 1);
    assert_eq!(feature_calls.load(Ordering::SeqCst), 1);
    app.close(None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feature_loads_into_global_root_service() {
    feature_case(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feature_can_import_scoped_root_explicitly() {
    feature_case(false).await;
}

#[tokio::test]
async fn independently_bootstrapped_services_do_not_share_partials() {
    let (_, a) = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        skip_process_env: true,
        load: vec![register_as("db", database)],
        ..Default::default()
    })
    .unwrap();
    let (_, b) = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        skip_process_env: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(a.get("db.host"), Some(json!("localhost")));
    assert_eq!(b.get("db.host"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn conditional_module_uses_root_bootstrap_env_even_when_service_skips_env() {
    use nest_config::{Condition, ConditionalModule};
    use nest_core::interfaces::module_definition_interface::NativeProvider;

    #[derive(Default)]
    struct Feature;
    let path =
        std::env::temp_dir().join(format!("nestrs-config-conditional-{}", std::process::id()));
    std::fs::write(
        &path,
        "NESTRS_COND_TEST_ENABLED=true\nNESTRS_COND_TEST_DISABLED=FaLsE\n",
    )
    .unwrap();
    let (config, service) = ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        skip_process_env: true,
        ..Default::default()
    })
    .unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(service.get("NESTRS_COND_TEST_DISABLED"), None);

    let module = |name: &str| {
        let mut meta = ModuleMetadata::new::<Feature>(name);
        let token = InjectionToken::named(name);
        meta.providers
            .push(NativeProvider::value(token.clone(), name, Arc::new(true)));
        meta.exports.push(token);
        ModuleDefinition::dynamic_module(meta)
    };
    let active = ConditionalModule::register_when(
        module("enabled"),
        Condition::Predicate(Box::new(|env| {
            env.iter()
                .any(|(key, value)| key == "NESTRS_COND_TEST_ENABLED" && value == "true")
        })),
        &service,
    );
    let disabled =
        ConditionalModule::register_when(module("disabled"), "NESTRS_COND_TEST_DISABLED", &service);
    let mut root = ModuleMetadata::new::<Root>("Root");
    root.imports.extend([config, active, disabled]);
    let app = NestFactory::createApplicationContext(
        ModuleDefinition::static_module(root),
        NestFactoryOptions::embedded(),
    )
    .await
    .unwrap();
    let enabled = app
        .get(&InjectionToken::named("enabled"), None)
        .unwrap()
        .one()
        .unwrap();
    assert_eq!(enabled.downcast_ref::<bool>(), Some(&true));
    assert!(app.get(&InjectionToken::named("disabled"), None).is_err());
    app.close(None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn async_validation_completes_before_load_factories_and_di() {
    let calls = Arc::new(AtomicUsize::new(0));
    let state = calls.clone();
    let opts = ConfigModuleOptions {
        ignore_env_file: true,
        validate_predefined: Some(false),
        load: vec![register_as("db", move || {
            assert_eq!(state.fetch_add(1, Ordering::SeqCst), 1);
            database()
        })],
        ..Default::default()
    };
    let validator_state = calls.clone();
    let (root, service) = ConfigModule::for_root_async(opts, move |mut input| async move {
        tokio::task::yield_now().await;
        assert!(input.is_empty());
        assert_eq!(validator_state.fetch_add(1, Ordering::SeqCst), 0);
        input.insert("PORT".into(), json!(3000));
        Ok(input)
    })
    .await
    .unwrap();
    let app = NestFactory::createApplicationContext(root, NestFactoryOptions::embedded())
        .await
        .unwrap();
    let injected = app
        .get(&InjectionToken::of::<ConfigService>(), None)
        .unwrap()
        .one()
        .unwrap()
        .downcast::<ConfigService>()
        .unwrap();
    assert!(Arc::ptr_eq(&service, &injected));
    assert_eq!(service.get_typed::<u16>("PORT").unwrap(), Some(3000));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    app.close(None).await.unwrap();
}

#[tokio::test]
async fn async_validation_failure_prevents_load_and_conflicts_are_rejected() {
    let failed = ConfigModule::for_root_async(
        ConfigModuleOptions {
            ignore_env_file: true,
            load: vec![register_as("fail_if_loaded", || {
                panic!("factory ran despite validation failure")
            })],
            ..Default::default()
        },
        |_| async {
            tokio::task::yield_now().await;
            Err(nest_config::ConfigModuleError::Validation(
                "bad input".into(),
            ))
        },
    )
    .await;
    assert!(
        matches!(failed, Err(nest_config::ConfigModuleError::Validation(message)) if message == "bad input")
    );
    let duplicate = ConfigModule::for_root_async(
        ConfigModuleOptions {
            validate: Some(Box::new(Ok)),
            ..Default::default()
        },
        |_| async { panic!("only one validator may run") },
    )
    .await;
    assert!(
        matches!(duplicate, Err(nest_config::ConfigModuleError::Validation(message)) if message.contains("one validator"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn safe_set_notifies_other_threads_and_updates_projected_env() {
    let file = std::env::temp_dir().join(format!("nestrs-native-set-{}", std::process::id()));
    std::fs::write(&file, "NESTRS_RT_SET_A=before\nNESTRS_RT_SET_B=${NESTRS_RT_SET_A}/next\nNESTRS_RT_SET_C=${NESTRS_RT_SET_B}/again\n").unwrap();
    let (_, service) = ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(file.clone().into()),
        cache: true,
        expand_variables: true,
        ..Default::default()
    })
    .unwrap();
    std::fs::remove_file(file).unwrap();
    let (_, isolated) = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        ..Default::default()
    })
    .unwrap();
    let mut changes = service.changes();
    assert_eq!(
        service.get("NESTRS_RT_SET_C"),
        Some(json!("before/next/again"))
    );
    let writer = service.clone();
    tokio::spawn(async move { writer.set("NESTRS_RT_SET_A", json!("after")).unwrap() })
        .await
        .unwrap();
    let event = changes.try_recv().unwrap();
    assert_eq!(event.path, "NESTRS_RT_SET_A");
    assert_eq!(event.old_value, Some(json!("before")));
    assert_eq!(event.new_value, json!("after"));
    assert!(matches!(
        changes.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert_eq!(
        service.get("NESTRS_RT_SET_C"),
        Some(json!("after/next/again"))
    );
    assert_eq!(isolated.get("NESTRS_RT_SET_A"), None);
    assert_eq!(std::env::var_os("NESTRS_RT_SET_A"), None);

    assert!(
        matches!(service.set("NESTRS_RT_SET_A", json!("x".repeat(128 * 1024))),
        Err(nest_config::ConfigError::ExpansionTooLong(key)) if key == "NESTRS_RT_SET_B")
    );
    assert_eq!(service.get("NESTRS_RT_SET_A"), Some(json!("after")));
    assert!(matches!(
        changes.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));

    service
        .set("db.replicas[0].host", json!("example"))
        .unwrap();
    assert_eq!(service.get("db.replicas[0].host"), Some(json!("example")));
    assert_eq!(service.get("db.replicas.0.host"), Some(json!("example")));
    assert!(matches!(
        service.set("db.replicas[200000].host", json!("too sparse")),
        Err(nest_config::ConfigError::ArrayIndexTooLarge(_))
    ));
    assert_eq!(service.get("db.replicas[0].host"), Some(json!("example")));
}
