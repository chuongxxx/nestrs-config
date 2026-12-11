use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Mutex;

#[derive(Default)]
pub struct ConfigService(Mutex<crate::settings::ConfigService>);

impl ConfigService {
    pub(crate) fn new(service: crate::settings::ConfigService) -> Self {
        Self(Mutex::new(service))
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
