use nest_config::settings::{
    ConfigFactoryRegistration, ConfigModule, ConfigModuleOptions, ConfigService,
};
use serde_json::{Map, Value, json};

use super::database;

pub struct AppModule {
    config_service: ConfigService,
    db_config: Option<Map<String, Value>>,
}

impl AppModule {
    pub fn with_env_vars() -> Self {
        Self::from_options(ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: false,
            load: vec![obj_registration()],
            ..Default::default()
        })
    }

    pub fn with_expanded_env_vars_ignore_process_env(
        env_file_path: impl Into<nest_config::settings::EnvFilePath>,
    ) -> Self {
        Self::from_options(ConfigModuleOptions {
            env_file_path: Some(env_file_path.into()),
            ignore_env_vars: true,
            skip_process_env: true,
            expand_variables: true,
            expand_variable_options: Some(nest_config::settings::utils::ExpandOptions {
                process_env: Some(Default::default()),
            }),
            ..Default::default()
        })
    }

    pub fn with_loaded_configurations() -> Self {
        Self::from_options(ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            load: vec![database::registration()],
            ..Default::default()
        })
    }

    pub fn with_loaded_async_configurations() -> Self {
        // Upstream accepts Promise.resolve(databaseConfig). The Rust core load
        // surface is synchronous, so this fixture represents the awaited value.
        Self::with_loaded_configurations()
    }

    fn from_options(options: ConfigModuleOptions) -> Self {
        let mut config_service = ConfigModule::create_config_service(&options)
            .expect("app module config service should build");
        let db_config = config_service
            .get("database")
            .and_then(|value| value.as_object().cloned());

        Self {
            config_service,
            db_config,
        }
    }

    pub fn get_env_variable(&mut self, key: &str) -> Option<Value> {
        self.config_service.get(key)
    }

    pub fn get_env_variable_or_default(&mut self, key: &str, default_value: Value) -> Value {
        self.config_service.get_or_default(key, default_value)
    }

    pub fn get_env_variable_or_throw(&mut self, key: &str) -> Value {
        self.config_service
            .get_or_throw(key)
            .expect("config key should exist")
    }

    pub fn get_database_host(&mut self) -> Option<Value> {
        self.config_service.get("database.host")
    }

    pub fn get_database_config(&self) -> Option<&Map<String, Value>> {
        self.db_config.as_ref()
    }
}

fn obj_registration() -> ConfigFactoryRegistration {
    ConfigFactoryRegistration::new("obj", || {
        Map::from_iter([("test".to_owned(), json!("true"))])
    })
}
