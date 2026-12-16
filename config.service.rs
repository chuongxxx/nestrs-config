use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Mutex;

#[derive(Default)]
pub struct ConfigService(Mutex<crate::settings::ConfigService>);

impl ConfigService {
    pub(crate) fn new(service: crate::settings::ConfigService) -> Self {
        Self(Mutex::new(service))
    }

    pub(crate) fn merge_partial(&self, key: &str, value: crate::ConfigObject) {
        self.0.lock().unwrap().merge_partial(key, value);
    }

    pub(crate) fn projected_environment(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap().projected_environment()
    }

    /// Write a value and broadcast one event, without changing std::env.
    pub fn set(&self, key: &str, value: Value) -> Result<(), crate::ConfigError> {
        self.0.lock().unwrap().set_native(key, value)
    }

    /// Subscribe to subsequent set calls. A lagging receiver may miss events.
    pub fn changes(&self) -> tokio::sync::broadcast::Receiver<crate::ConfigChangeEvent> {
        self.0.lock().unwrap().changes()
    }

    pub fn get_or_default(&self, key: &str, default_value: Value) -> Value {
        self.0.lock().unwrap().get_or_default(key, default_value)
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key)
    }

    pub fn get_or_throw(&self, key: &str) -> Result<Value, crate::settings::ConfigError> {
        self.0.lock().unwrap().get_or_throw(key)
    }

    pub fn get_typed<T: DeserializeOwned>(&self, key: &str) -> serde_json::Result<Option<T>> {
        self.get(key).map(serde_json::from_value).transpose()
    }
}
