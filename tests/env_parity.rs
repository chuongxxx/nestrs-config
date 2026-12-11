use nest_config::settings::{ConfigModule, ConfigModuleOptions, ConfigService, EnvFilePath};
use serde_json::json;
use std::{
    env, fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

#[test]
fn load_env_loads_variables_from_env_file() {
    let path = temp_env_path("load_env");
    fs::write(&path, "NESTRS_LOAD_ENV_PORT=4000\n").unwrap();

    remove_env("NESTRS_LOAD_ENV_PORT");
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        ignore_env_vars: true,
        ..Default::default()
    })
    .unwrap();

    assert!(ConfigModule::env_variables_loaded());
    assert_eq!(env::var("NESTRS_LOAD_ENV_PORT").unwrap(), "4000");

    cleanup_env(&["NESTRS_LOAD_ENV_PORT"]);
    let _ = fs::remove_file(path);
}

#[test]
fn skip_process_env_still_assigns_loaded_env_to_process_env() {
    let path = temp_env_path("skip_process_assign");
    fs::write(&path, "NESTRS_SKIP_ASSIGN_VALUE=from_file\n").unwrap();

    cleanup_env(&["NESTRS_SKIP_ASSIGN_VALUE"]);
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        ignore_env_vars: true,
        skip_process_env: true,
        ..Default::default()
    })
    .unwrap();

    assert_eq!(env::var("NESTRS_SKIP_ASSIGN_VALUE").unwrap(), "from_file");

    cleanup_env(&["NESTRS_SKIP_ASSIGN_VALUE"]);
    let _ = fs::remove_file(path);
}

#[test]
fn create_config_service_keeps_unvalidated_env_live_when_cache_is_disabled() {
    let path = temp_env_path("live_process_env");
    fs::write(&path, "NESTRS_LIVE_ENV_VALUE=from_file\n").unwrap();

    cleanup_env(&["NESTRS_LIVE_ENV_VALUE"]);
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        ignore_env_vars: true,
        cache: false,
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        service.get("NESTRS_LIVE_ENV_VALUE"),
        Some(json!("from_file"))
    );
    set_env("NESTRS_LIVE_ENV_VALUE", "changed");
    assert_eq!(service.get("NESTRS_LIVE_ENV_VALUE"), Some(json!("changed")));

    cleanup_env(&["NESTRS_LIVE_ENV_VALUE"]);
    let _ = fs::remove_file(path);
}

#[test]
fn load_multiple_env_uses_first_file_as_highest_priority() {
    let first = temp_env_path("multiple_first");
    let second = temp_env_path("multiple_second");
    fs::write(
        &first,
        "NESTRS_MULTI_PORT=3000\nNESTRS_MULTI_TIMEOUT=5000\n",
    )
    .unwrap();
    fs::write(&second, "NESTRS_MULTI_PORT=4000\n").unwrap();

    cleanup_env(&["NESTRS_MULTI_PORT", "NESTRS_MULTI_TIMEOUT"]);
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(EnvFilePath::from(vec![first.clone(), second.clone()])),
        ignore_env_vars: true,
        ..Default::default()
    })
    .unwrap();

    assert_eq!(env::var("NESTRS_MULTI_PORT").unwrap(), "3000");
    assert_eq!(env::var("NESTRS_MULTI_TIMEOUT").unwrap(), "5000");

    cleanup_env(&["NESTRS_MULTI_PORT", "NESTRS_MULTI_TIMEOUT"]);
    let _ = fs::remove_file(first);
    let _ = fs::remove_file(second);
}

#[test]
fn load_priority_prefers_process_env_over_dotenv_by_default() {
    let path = temp_env_path("priority");
    fs::write(&path, "NESTRS_PRIORITY_PORT=4000\n").unwrap();

    set_env("NESTRS_PRIORITY_PORT", "8000");
    set_env("NESTRS_PRIORITY_NAME", "TEST");
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        ..Default::default()
    })
    .unwrap();

    let mut service = ConfigService::default();
    assert_eq!(service.get("NESTRS_PRIORITY_PORT"), Some(json!("8000")));
    assert_eq!(service.get("NESTRS_PRIORITY_NAME"), Some(json!("TEST")));

    cleanup_env(&["NESTRS_PRIORITY_PORT", "NESTRS_PRIORITY_NAME"]);
    let _ = fs::remove_file(path);
}

#[test]
fn override_env_controls_whether_dotenv_replaces_existing_process_env() {
    let path = temp_env_path("override");
    fs::write(&path, "NESTRS_OVERRIDE_EXISTING_VAR=new_value\n").unwrap();

    set_env("NESTRS_OVERRIDE_EXISTING_VAR", "original_value");
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        override_existing: false,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        env::var("NESTRS_OVERRIDE_EXISTING_VAR").unwrap(),
        "original_value"
    );

    set_env("NESTRS_OVERRIDE_EXISTING_VAR", "original_value");
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        override_existing: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        env::var("NESTRS_OVERRIDE_EXISTING_VAR").unwrap(),
        "new_value"
    );

    cleanup_env(&["NESTRS_OVERRIDE_EXISTING_VAR"]);
    let _ = fs::remove_file(path);
}

#[test]
fn cache_keeps_first_process_env_value_when_enabled() {
    set_env("NESTRS_CACHE_NAME", "TEST");
    let mut service = ConfigService::default();
    service.set_cache_enabled(true);

    assert_eq!(service.get("NESTRS_CACHE_NAME"), Some(json!("TEST")));
    set_env("NESTRS_CACHE_NAME", "CHANGED");
    assert_eq!(service.get("NESTRS_CACHE_NAME"), Some(json!("TEST")));

    cleanup_env(&["NESTRS_CACHE_NAME"]);
}

#[test]
fn cache_disabled_reads_updated_process_env_value() {
    set_env("NESTRS_CACHELESS_NAME", "TEST");
    let mut service = ConfigService::default();

    assert_eq!(service.get("NESTRS_CACHELESS_NAME"), Some(json!("TEST")));
    set_env("NESTRS_CACHELESS_NAME", "CHANGED");
    assert_eq!(service.get("NESTRS_CACHELESS_NAME"), Some(json!("CHANGED")));

    cleanup_env(&["NESTRS_CACHELESS_NAME"]);
}

#[test]
fn update_env_set_updates_direct_and_interpolated_values() {
    let path = temp_env_path("expanded_update");
    fs::write(
        &path,
        "NESTRS_UPDATE_URL=myapp.test\nNESTRS_UPDATE_EMAIL=support@${NESTRS_UPDATE_URL}\n",
    )
    .unwrap();

    cleanup_env(&["NESTRS_UPDATE_URL", "NESTRS_UPDATE_EMAIL"]);
    let mut service = ConfigService::default();
    service.set_env_file_paths([path.clone()]);

    assert_eq!(service.get("NESTRS_UPDATE_URL"), None);
    service
        .set("NESTRS_UPDATE_URL", json!("yourapp.test"))
        .unwrap();

    assert_eq!(
        service.get("NESTRS_UPDATE_URL"),
        Some(json!("yourapp.test"))
    );
    assert_eq!(
        service.get("NESTRS_UPDATE_EMAIL"),
        Some(json!("support@yourapp.test"))
    );

    cleanup_env(&["NESTRS_UPDATE_URL", "NESTRS_UPDATE_EMAIL"]);
    let _ = fs::remove_file(path);
}

#[test]
fn load_env_expanded_expands_values_during_for_root() {
    let path = temp_env_path("expanded_load");
    fs::write(
        &path,
        "NESTRS_EXPANDED_URL=myapp.test\nNESTRS_EXPANDED_EMAIL=support@${NESTRS_EXPANDED_URL}\n",
    )
    .unwrap();

    cleanup_env(&["NESTRS_EXPANDED_URL", "NESTRS_EXPANDED_EMAIL"]);
    ConfigModule::for_root(ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        ignore_env_vars: true,
        expand_variables: true,
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        env::var("NESTRS_EXPANDED_EMAIL").unwrap(),
        "support@myapp.test"
    );

    cleanup_env(&["NESTRS_EXPANDED_URL", "NESTRS_EXPANDED_EMAIL"]);
    let _ = fs::remove_file(path);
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

fn cleanup_env(keys: &[&str]) {
    for key in keys {
        remove_env(key);
    }
}
