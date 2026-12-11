use nest_config::settings::{
    ConfigModule, ConfigModuleOptions, EnvFilePath,
    interfaces::{SchemaValidationOptions, ValidationError, ValidationResult, ValidationSchema},
};
use serde_json::{Map, Value, json};
use std::{
    env, fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "fixtures/app_module.rs"]
mod app_module;
#[path = "fixtures/database.rs"]
mod database;

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

#[test]
fn optional_generic_allows_known_keys_dot_paths_and_defaults() {
    let _env = EnvGuard::new(&["NESTRS_WORKER_PORT", "NESTRS_WORKER_PORT2"]);
    set_env("NESTRS_WORKER_PORT", "3000");
    let mut app = app_module::AppModule::with_env_vars();

    assert_eq!(
        app.get_env_variable("NESTRS_WORKER_PORT"),
        Some(json!("3000"))
    );
    assert_eq!(app.get_env_variable("obj"), Some(json!({ "test": "true" })));
    assert_eq!(app.get_env_variable("obj.test"), Some(json!("true")));
    assert_eq!(
        app.get_env_variable_or_default("obj.test2", json!(true)),
        json!(true)
    );
    assert_eq!(
        app.get_env_variable_or_default("NESTRS_WORKER_PORT2", json!("default")),
        json!("default")
    );
}

#[test]
fn optional_generic_get_or_throw_supports_dot_paths_and_defaults() {
    let _env = EnvGuard::new(&["NESTRS_WORKER_THROW_PORT"]);
    set_env("NESTRS_WORKER_THROW_PORT", "3000");
    let mut app = app_module::AppModule::with_env_vars();

    assert_eq!(
        app.get_env_variable_or_throw("NESTRS_WORKER_THROW_PORT"),
        json!("3000")
    );
    assert_eq!(app.get_env_variable_or_throw("obj.test"), json!("true"));
}

#[test]
fn type_inference_validated_preserves_optional_and_required_values_at_runtime() {
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        skip_process_env: true,
        validate: Some(Box::new(|_| {
            Ok(Map::from_iter([
                ("OPTIONAL_KEY".to_owned(), Value::Null),
                ("REQUIRED_KEY".to_owned(), json!("test-value")),
            ]))
        })),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("OPTIONAL_KEY"), Some(Value::Null));
    assert_eq!(service.get("REQUIRED_KEY"), Some(json!("test-value")));
    assert_eq!(
        service.get_or_default("MISSING_OPTIONAL", json!("default")),
        json!("default")
    );
    assert_eq!(service.get_or_throw("OPTIONAL_KEY").unwrap(), Value::Null);
}

#[test]
fn type_inference_unvalidated_required_values_can_still_be_missing() {
    let _env = EnvGuard::new(&["REQUIRED_KEY"]);
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        skip_process_env: true,
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("REQUIRED_KEY"), None);
    assert!(service.get_or_throw("REQUIRED_KEY").is_err());
}

#[test]
fn load_env_expanded_ignore_process_env_uses_dotenv_value_for_expansion() {
    let path = temp_env_path("worker_p_expanded_ignore_process");
    let _files = FileGuard::new(vec![path.clone()]);
    let _env = EnvGuard::new(&["NESTRS_WORKER_URL", "NESTRS_WORKER_EMAIL"]);
    fs::write(
        &path,
        "NESTRS_WORKER_URL=myapp.test\nNESTRS_WORKER_EMAIL=support@${NESTRS_WORKER_URL}\n",
    )
    .unwrap();
    set_env("NESTRS_WORKER_URL", "process-app.test");

    let mut app = app_module::AppModule::with_expanded_env_vars_ignore_process_env(path);

    assert_eq!(
        app.get_env_variable("NESTRS_WORKER_EMAIL"),
        Some(json!("support@myapp.test"))
    );
    assert_eq!(
        env::var("NESTRS_WORKER_EMAIL").unwrap(),
        "support@myapp.test"
    );
}

#[test]
fn load_files_async_is_represented_by_pre_resolved_registration() {
    let mut app = app_module::AppModule::with_loaded_async_configurations();

    assert_eq!(app.get_database_host(), Some(json!("host")));
    assert_eq!(
        app.get_database_config()
            .and_then(|config| config.get("host")),
        Some(&json!("host"))
    );
    assert_eq!(
        app.get_database_config()
            .and_then(|config| config.get("port")),
        Some(&json!(4000))
    );
}

#[test]
fn validation_schema_adapter_transforms_and_reports_schema_errors() {
    let path = temp_env_path("worker_p_schema_adapter");
    let _files = FileGuard::new(vec![path.clone()]);
    let _env = EnvGuard::new(&["PORT", "DATABASE_NAME"]);
    fs::write(&path, "PORT=4000\nDATABASE_NAME=test\n").unwrap();

    let adapter: ValidationSchema = Arc::new(
        |mut config: nest_config::settings::types::ConfigObject,
         options: &SchemaValidationOptions|
         -> ValidationResult {
            assert!(options.allow_unknown);
            let port = config
                .get("PORT")
                .and_then(Value::as_str)
                .ok_or_else(|| ValidationError::new("PORT is required"))?
                .parse::<u16>()
                .map_err(|_| ValidationError::new("PORT must be a number"))?;
            config.insert("PORT".to_owned(), json!(port));
            Ok(config)
        },
    );

    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        env_file_path: Some(EnvFilePath::from(path)),
        ignore_env_vars: true,
        skip_process_env: true,
        validation_schema_adapter: Some(adapter),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("PORT"), Some(json!(4000)));
    assert_eq!(service.get("DATABASE_NAME"), Some(json!("test")));

    let failing_adapter: ValidationSchema = Arc::new(
        |_: nest_config::settings::types::ConfigObject,
         _: &SchemaValidationOptions|
         -> ValidationResult { Err(ValidationError::new("PORT is required")) },
    );
    let error = match ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        validation_schema_adapter: Some(failing_adapter),
        ..Default::default()
    }) {
        Ok(_) => panic!("failing validation schema adapter should error"),
        Err(error) => error,
    };

    assert_eq!(
        error.to_string(),
        "config validation error: PORT is required"
    );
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

struct EnvGuard {
    keys: Vec<&'static str>,
}

impl EnvGuard {
    fn new(keys: &[&'static str]) -> Self {
        cleanup_env(keys);
        Self {
            keys: keys.to_vec(),
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        cleanup_env(&self.keys);
    }
}

struct FileGuard {
    paths: Vec<PathBuf>,
}

impl FileGuard {
    fn new(paths: Vec<PathBuf>) -> Self {
        Self { paths }
    }
}

impl Drop for FileGuard {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = fs::remove_file(path);
        }
    }
}
