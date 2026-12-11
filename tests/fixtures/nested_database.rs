use nest_config::settings::ConfigFactoryRegistration;
use serde_json::{Map, json};

pub fn registration() -> ConfigFactoryRegistration {
    ConfigFactoryRegistration::new("database.driver", || {
        Map::from_iter([
            ("host".to_owned(), json!("host")),
            ("port".to_owned(), json!(4000)),
        ])
    })
}
