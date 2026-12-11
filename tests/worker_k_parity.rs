use nest_config::settings::{
    ConfigModule, ConfigModuleError, ConfigModuleOptions, ConfigService, EnvFilePath,
    interfaces::{SchemaValidationOptions, ValidationError, ValidationResult, ValidationSchema},
    types::Parser as TypesParser,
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

#[path = "fixtures/database.rs"]
mod database;
#[path = "fixtures/nested_database.rs"]
mod nested_database;
#[path = "fixtures/symbol_database.rs"]
mod symbol_database;

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

#[test]
fn load_files_returns_registered_configuration() {
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        load: vec![database::registration()],
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("database.host"), Some(json!("host")));
    assert_eq!(service.get("database.port"), Some(json!(4000)));
}

#[test]
fn load_nested_files_returns_nested_registered_configuration() {
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        load: vec![nested_database::registration()],
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("database.driver.host"), Some(json!("host")));
    assert_eq!(service.get("database.driver.port"), Some(json!(4000)));
}

#[test]
fn load_multiple_env_files_uses_first_file_as_highest_priority() {
    let first = temp_env_path("worker_k_multi_first");
    let second = temp_env_path("worker_k_multi_second");
    let _files = FileGuard::new(vec![first.clone(), second.clone()]);
    let _env = EnvGuard::new(&["NESTRS_WORKER_K_PORT", "NESTRS_WORKER_K_TIMEOUT"]);
    fs::write(
        &first,
        "NESTRS_WORKER_K_PORT=3000\nNESTRS_WORKER_K_TIMEOUT=5000\n",
    )
    .unwrap();
    fs::write(&second, "NESTRS_WORKER_K_PORT=4000\n").unwrap();

    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        env_file_path: Some(EnvFilePath::from(vec![first.clone(), second.clone()])),
        ignore_env_vars: true,
        skip_process_env: true,
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("NESTRS_WORKER_K_PORT"), Some(json!("3000")));
    assert_eq!(service.get("NESTRS_WORKER_K_TIMEOUT"), Some(json!("5000")));
}

#[test]
fn load_priority_prefers_process_env_over_dotenv_before_validation_transform() {
    let path = temp_env_path("worker_k_priority_valid");
    let _files = FileGuard::new(vec![path.clone()]);
    let _env = EnvGuard::new(&[
        "NESTRS_WORKER_K_VALIDATE_PORT",
        "NESTRS_WORKER_K_DATABASE_NAME",
    ]);
    fs::write(
        &path,
        "NESTRS_WORKER_K_VALIDATE_PORT=4000\nNESTRS_WORKER_K_DATABASE_NAME=from_file\n",
    )
    .unwrap();

    set_env("NESTRS_WORKER_K_VALIDATE_PORT", "8000");
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        validate: Some(Box::new(|config| {
            Ok(Map::from_iter([
                (
                    "NESTRS_WORKER_K_VALIDATE_PORT".to_owned(),
                    json!(
                        config
                            .get("NESTRS_WORKER_K_VALIDATE_PORT")
                            .and_then(Value::as_str)
                            .unwrap()
                            .parse::<u16>()
                            .unwrap()
                    ),
                ),
                (
                    "NESTRS_WORKER_K_DATABASE_NAME".to_owned(),
                    config
                        .get("NESTRS_WORKER_K_DATABASE_NAME")
                        .cloned()
                        .unwrap(),
                ),
            ]))
        })),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        service.get("NESTRS_WORKER_K_VALIDATE_PORT"),
        Some(json!(8000))
    );
    assert_eq!(
        service.get("NESTRS_WORKER_K_DATABASE_NAME"),
        Some(json!("from_file"))
    );
}

#[test]
fn load_priority_uses_last_registered_config_for_same_token() {
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        load: vec![
            nest_config::settings::ConfigFactoryRegistration::new("database", || {
                Map::from_iter([("host".to_owned(), json!("first"))])
            }),
            nest_config::settings::ConfigFactoryRegistration::new("database", || {
                Map::from_iter([("host".to_owned(), json!("second"))])
            }),
        ],
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("database.host"), Some(json!("second")));
}

#[test]
fn skip_predefined_ignores_process_env_when_service_provider_skips_process_env() {
    let _env = EnvGuard::new(&["NESTRS_WORKER_K_RANDOM_PREDEFINED"]);
    set_env("NESTRS_WORKER_K_RANDOM_PREDEFINED", "test");

    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        skip_process_env: true,
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("NESTRS_WORKER_K_RANDOM_PREDEFINED"), None);
}

#[test]
fn validate_function_prevents_bootstrap_when_validation_fails() {
    let error = ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        validate: Some(Box::new(|_| {
            Err(ConfigModuleError::Validation("Validation error".to_owned()))
        })),
        ..Default::default()
    })
    .unwrap_err();

    assert_eq!(
        error.to_string(),
        "config validation error: Validation error"
    );
}

#[test]
fn validate_function_can_parse_loaded_env_variables() {
    let path = temp_env_path("worker_k_validate_parse");
    let _files = FileGuard::new(vec![path.clone()]);
    let _env = EnvGuard::new(&[
        "NESTRS_WORKER_K_PARSE_PORT",
        "NESTRS_WORKER_K_PARSE_DATABASE_NAME",
    ]);
    fs::write(
        &path,
        "NESTRS_WORKER_K_PARSE_PORT=4000\nNESTRS_WORKER_K_PARSE_DATABASE_NAME=test\n",
    )
    .unwrap();

    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        env_file_path: Some(path.clone().into()),
        ignore_env_vars: true,
        skip_process_env: true,
        validate: Some(Box::new(|config| {
            Ok(Map::from_iter([
                (
                    "NESTRS_WORKER_K_PARSE_PORT".to_owned(),
                    json!(
                        config
                            .get("NESTRS_WORKER_K_PARSE_PORT")
                            .and_then(Value::as_str)
                            .unwrap()
                            .parse::<u16>()
                            .unwrap()
                    ),
                ),
                (
                    "NESTRS_WORKER_K_PARSE_DATABASE_NAME".to_owned(),
                    config
                        .get("NESTRS_WORKER_K_PARSE_DATABASE_NAME")
                        .cloned()
                        .unwrap(),
                ),
            ]))
        })),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("NESTRS_WORKER_K_PARSE_PORT"), Some(json!(4000)));
    assert_eq!(
        service.get("NESTRS_WORKER_K_PARSE_DATABASE_NAME"),
        Some(json!("test"))
    );
}

#[test]
fn optional_validation_can_omit_optional_values_without_env_assignment() {
    let _env = EnvGuard::new(&["NESTRS_WORKER_K_OPTIONAL"]);
    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        skip_process_env: true,
        validate: Some(Box::new(|_| Ok(Map::new()))),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(service.get("NESTRS_WORKER_K_OPTIONAL"), None);
    assert!(env::var("NESTRS_WORKER_K_OPTIONAL").is_err());
}

#[test]
fn optional_validation_does_not_assign_complex_objects_to_process_env() {
    let _env = EnvGuard::new(&["NESTRS_WORKER_K_COMPLEX"]);
    ConfigModule::for_root(ConfigModuleOptions {
        ignore_env_file: true,
        ignore_env_vars: true,
        validate: Some(Box::new(|_| {
            Ok(Map::from_iter([(
                "NESTRS_WORKER_K_COMPLEX".to_owned(),
                json!({ "hello": "there" }),
            )]))
        })),
        ..Default::default()
    })
    .unwrap();
    assert!(env::var("NESTRS_WORKER_K_COMPLEX").is_err());
}

#[test]
fn symbol_database_fixture_preserves_symbol_provider_token_shape() {
    assert_eq!(
        symbol_database::registered_token_text(),
        "CONFIGURATION(Symbol(database))"
    );
}

#[test]
fn config_service_accepts_custom_parser_for_interpolated_env_updates() {
    let path = temp_env_path("worker_k_custom_parser");
    let _files = FileGuard::new(vec![path.clone()]);
    let _env = EnvGuard::new(&[
        "NESTRS_WORKER_K_CUSTOM_SOURCE",
        "NESTRS_WORKER_K_CUSTOM_FROM_PARSER",
    ]);
    fs::write(&path, "ignored").unwrap();

    let mut service = ConfigService::default();
    service.set_env_file_paths([path.clone()]);
    service.set_parser(|_| {
        Ok(Map::from_iter([(
            "NESTRS_WORKER_K_CUSTOM_FROM_PARSER".to_owned(),
            json!("parsed ${NESTRS_WORKER_K_CUSTOM_SOURCE}"),
        )]))
    });

    service
        .set("NESTRS_WORKER_K_CUSTOM_SOURCE", json!("value"))
        .unwrap();

    assert_eq!(
        env::var("NESTRS_WORKER_K_CUSTOM_FROM_PARSER").unwrap(),
        "parsed value"
    );
}

#[test]
fn custom_parser_for_root_uses_module_parser_option() {
    let path = temp_env_path("worker_k_module_parser");
    let _files = FileGuard::new(vec![path.clone()]);
    let _env = EnvGuard::new(&["NESTRS_WORKER_K_MODULE_PARSER"]);
    fs::write(&path, "ignored").unwrap();

    let parser: TypesParser = std::sync::Arc::new(|_| {
        nest_config::settings::types::ConfigObject::from([(
            "NESTRS_WORKER_K_MODULE_PARSER".to_owned(),
            json!("from-parser"),
        )])
    });

    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        env_file_path: Some(path.into()),
        ignore_env_vars: true,
        skip_process_env: true,
        parser: Some(parser),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        service.get("NESTRS_WORKER_K_MODULE_PARSER"),
        Some(json!("from-parser"))
    );
}

#[test]
fn validation_schema_adapter_parity_validates_loaded_env() {
    let path = temp_env_path("worker_k_schema_adapter");
    let _files = FileGuard::new(vec![path.clone()]);
    let _env = EnvGuard::new(&[
        "NESTRS_WORKER_K_SCHEMA_PORT",
        "NESTRS_WORKER_K_SCHEMA_DATABASE_NAME",
    ]);
    fs::write(
        &path,
        "NESTRS_WORKER_K_SCHEMA_PORT=4000\nNESTRS_WORKER_K_SCHEMA_DATABASE_NAME=test\n",
    )
    .unwrap();

    let adapter: ValidationSchema = Arc::new(
        |mut config: nest_config::settings::types::ConfigObject,
         options: &SchemaValidationOptions|
         -> ValidationResult {
            assert!(options.allow_unknown);
            let port = config
                .get("NESTRS_WORKER_K_SCHEMA_PORT")
                .and_then(Value::as_str)
                .ok_or_else(|| ValidationError::new("port is required"))?
                .parse::<u16>()
                .map_err(|_| ValidationError::new("port must be numeric"))?;
            config.insert("NESTRS_WORKER_K_SCHEMA_PORT".to_owned(), json!(port));
            Ok(config)
        },
    );

    let mut service = ConfigModule::create_config_service(&ConfigModuleOptions {
        env_file_path: Some(path.into()),
        ignore_env_vars: true,
        skip_process_env: true,
        validation_schema_adapter: Some(adapter),
        ..Default::default()
    })
    .unwrap();

    assert_eq!(
        service.get("NESTRS_WORKER_K_SCHEMA_PORT"),
        Some(json!(4000))
    );
    assert_eq!(
        service.get("NESTRS_WORKER_K_SCHEMA_DATABASE_NAME"),
        Some(json!("test"))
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
