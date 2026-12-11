use nest_config::settings::{types::ConfigKey, utils};
use serde_json::json;

pub fn token() -> ConfigKey {
    ConfigKey::symbol("database")
}

pub fn registered_token_text() -> String {
    let registered = utils::register_as(token(), || json!({ "host": "host", "port": 4000 }));
    registered.config_token().to_owned()
}
