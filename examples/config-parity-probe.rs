use nest_config::{
    Condition, ConditionalModule, ConfigModule, ConfigModuleOptions, ConfigService,
    ModuleDefinition, register_as,
};
use nest_core::{
    NestFactory, NestFactoryOptions,
    injector::instance_wrapper::InjectionToken,
    interfaces::module_definition_interface::{ModuleMetadata, NativeProvider},
};
use serde_json::json;

#[derive(Default)]
struct Root;

fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let scenario = args[1].as_str();
    let mut opts = ConfigModuleOptions {
        env_file_path: Some(args[2].clone().into()),
        cache: matches!(scenario, "cache" | "mutate" | "mutate-validated"),
        skip_process_env: matches!(scenario, "skip" | "conditional"),
        ignore_env_vars: scenario == "ignore-env-vars",
        expand_variables: matches!(scenario, "expand" | "mutate" | "mutate-validated"),
        override_existing: scenario == "override",
        is_global: scenario == "feature",
        validate_predefined: matches!(
            scenario,
            "predefined" | "validated" | "async" | "mutate-validated"
        )
        .then_some(false),
        ..Default::default()
    };
    if matches!(scenario, "validated" | "mutate-validated") {
        let numeric_derived = scenario == "mutate-validated";
        opts.validate = Some(Box::new(move |mut input| {
            input.insert("CFG_TEST_FILE_ONLY".into(), json!("parsed-file"));
            let port = input["CFG_PORT"].as_str().unwrap().parse::<u16>().unwrap();
            input.insert("CFG_PORT".into(), json!(port));
            if numeric_derived {
                input.insert("CFG_TYPED".into(), json!(port));
            }
            Ok(input)
        }));
    }
    // Dedicated single-threaded child, before starting any runtime or other
    // OS thread. Change only the synthetic host value for live/cache cases
    // after root initialization.
    let mut opts = Some(opts);
    let initial = if scenario != "async" {
        let (root, cfg) = ConfigModule::for_root(opts.take().unwrap()).expect("initial module");
        let first = cfg.get("CFG_TEST_HOST_ONLY");
        unsafe { std::env::set_var("CFG_TEST_HOST_ONLY", "updated") };
        Some((root, cfg, first))
    } else {
        None
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        let (root, cfg, first) = if let Some(initial) = initial {
            initial
        } else {
            let (root, cfg) = ConfigModule::for_root_async(opts.take().unwrap(), |mut input| async move {
                tokio::task::yield_now().await;
                input.insert("CFG_TEST_FILE_ONLY".into(), json!("async-file"));
                let port = input["CFG_PORT"].as_str().unwrap().parse::<u16>().unwrap();
                input.insert("CFG_PORT".into(), json!(port));
                Ok(input)
            }).await.unwrap();
            let first = cfg.get("CFG_TEST_HOST_ONLY");
            (root, cfg, first)
        };

        let mut entry = ModuleMetadata::new::<Root>("Root");
        entry.imports.push(root);
        if scenario == "feature" {
            entry.imports.push(ConfigModule::for_feature(register_as("db", || {
                json!({"host":"localhost"}).as_object().unwrap().clone()
            })));
        }
        if scenario == "conditional" {
            let feature = |name: &str| {
                let mut module = ModuleMetadata::new::<Root>("TestConditionalFeature");
                module.providers.push(NativeProvider::value(
                    InjectionToken::named(name), name, std::sync::Arc::new(true),
                ));
                ModuleDefinition::dynamic_module(module)
            };
            entry.imports.push(ConditionalModule::register_when(
                feature("CONFIG_TEST_ON"),
                Condition::Predicate(Box::new(|env| env.iter().any(|(key, value)| {
                    key == "CFG_TEST_FILE_ONLY" && value == "file-value"
                }))),
                &cfg,
            ));
            entry.imports.push(ConditionalModule::register_when(
                feature("CONFIG_TEST_OFF"), "CFG_FEATURE_DISABLED", &cfg,
            ));
        }
        let app = NestFactory::createApplicationContext(
            ModuleDefinition::static_module(entry),
            NestFactoryOptions::embedded(),
        )
        .await
        .unwrap();
        let cfg = app
            .get(&InjectionToken::of::<ConfigService>(), None)
            .unwrap()
            .one()
            .unwrap()
            .downcast::<ConfigService>()
            .unwrap();
        let conditional = (scenario == "conditional").then(|| {
            ["CONFIG_TEST_ON", "CONFIG_TEST_OFF"].map(|token| {
                app.get(&InjectionToken::named(token), None).is_ok()
            })
        });
        let mutation = matches!(scenario, "mutate" | "mutate-validated").then(|| {
            let mut events = cfg.changes();
            let before = cfg.get("CFG_CHAIN");
            cfg.set("CFG_TEST_FILE_ONLY", json!("changed")).unwrap();
            cfg.set("CFG_PORT", json!(4201)).unwrap();
            cfg.set("db.replicas[0].host", json!("secondary")).unwrap();
            let changes = std::iter::from_fn(|| events.try_recv().ok()).map(|event| {
                json!({"path":event.path,"oldValue":event.old_value,"newValue":event.new_value})
            }).collect::<Vec<_>>();
            json!({
                "before": before, "after": cfg.get("CFG_CHAIN"), "fixed": cfg.get("CFG_FIXED"),
                "typed": cfg.get("CFG_TYPED"), "path": cfg.get("db.replicas[0].host"),
                "changes": changes,
            })
        });
        println!("{}", json!({
            "conditional": conditional, "mutation": mutation, "first": first, "after": cfg.get("CFG_TEST_HOST_ONLY"),
            "file": cfg.get("CFG_TEST_FILE_ONLY"), "processFile": std::env::var("CFG_TEST_FILE_ONLY").ok(),
            "partial": cfg.get("db.host"), "literal": cfg.get("CFG_LITERAL"),
            "quoted": cfg.get("CFG_QUOTED"), "port": cfg.get("CFG_PORT")
        }));
        app.close(None).await.unwrap();
    });
}
