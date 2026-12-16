# nestrs-config

NestRS configuration backed by the NestRS dependency-injection container.
Requires Rust 1.90 or newer. Use the crates.io package with
`cargo add nestrs-config` and import it as `nest_config` in Rust.

## Load configuration

```rust
use nest_config::{ConfigModule, ConfigModuleOptions};

let (config_module, config) = ConfigModule::for_root(ConfigModuleOptions {
    env_file_path: Some(".env".into()),
    is_global: true,
    ..Default::default()
})?;
let port: Option<String> = config.get_typed("PORT")?;
# let _ = (config_module, port);
# Ok::<(), Box<dyn std::error::Error>>(())
```

Import `config_module` in your application's NestRS module. Other providers
can inject `ConfigService`; they receive the same service returned by
`for_root`. Use `get` for optional JSON values, `get_or_throw` for required
ones, or `get_or_default` for a fallback. Host and unvalidated dotenv values
are strings. A validation callback can convert them, e.g. to a JSON number.

Lookup checks registered configuration first, then validated values, then
the process environment and the unvalidated dotenv fallback. Existing host
values normally win over dotenv; `override_existing` reverses this bootstrap
precedence. Enable `cache` to cache successful environment lookups. Set
`skip_process_env` to skip both host and unvalidated dotenv fallback;
validated values and registered config remain visible.
`validate_predefined: Some(false)` limits the validator's input, not later
environment lookups. For multiple files, the first defining a key wins and
interpolation is opt-in with `expand_variables`.

The public native API **does not mutate the process environment**. Unlike
NestJS, reading `std::env` directly or spawning a child does not see values
loaded into `ConfigService`. Read configuration through the service or pass
specific values explicitly to the child command. This avoids process-global
writes from multithreaded Rust. The lower-level `settings` module retains
legacy compatibility APIs; prefer the crate-root API for NestRS applications.

## Write settings and receive changes

```rust
# use nest_config::ConfigService;
# let config = ConfigService::default();
let mut changes = config.changes();
config.set("feature.enabled", serde_json::json!(true))?;
assert_eq!(changes.try_recv()?.path, "feature.enabled");
# Ok::<(), Box<dyn std::error::Error>>(())
```

The NestJS `changes$` stream is a bounded Tokio broadcast receiver in Rust.
Consumers may receive a lag error if they fall behind. `set` changes this
root's effective environment and refreshes dependent dotenv variables, but
does not update the actual process environment or other application roots.
Oversized interpolations return an error before the write is applied. Rust
JSON arrays also reject sparse indexes at or above 65,536.

## Await async validation

Use `ConfigModule::for_root_async(options, validator).await` when validation
requires async work. The validator takes the same merged `ConfigObject` as
a synchronous validator and returns a future resolving to
`Result<ConfigObject, ConfigModuleError>`. It runs before service registration
and before the `load` factories; a failed validator aborts module creation.
Use either the async callback or a validator/schema in `options`, not both.

## Register a named feature

```rust
use nest_config::{ConfigModule, get_config_token, register_as};
use serde_json::{Map, Value};

let db = register_as("db", || {
    Map::from_iter([("host".into(), Value::String("localhost".into()))])
});
let feature = ConfigModule::for_feature(db);
let db_token = get_config_token("db");
# let _ = (feature, db_token);
```

Import `feature` alongside the global root configuration. After bootstrap,
`ConfigService::get("db.host")` returns the registered value. Use
`get_config_token("db")` to inject the whole `ConfigObject` directly.
For a non-global root, use `for_feature_with_root(db, root_definition)`, or
put the registration in `ConfigModuleOptions::load` to export it from the root.

## Register a conditional module

Once the root is built, pass its service explicitly:
`ConditionalModule::register_when(feature_module, "ENABLE_FEATURE", &config)`.
The module is skipped only if that environment key is `false` (case-insensitive).
Use `Condition::Predicate` for a custom check. The decision uses the root's
effective bootstrap environment, even if `skip_process_env` prevents the
service from returning those values. No cross-application readiness flag is
needed by this native API.

## Verify against NestJS

```sh
cargo test --locked --all-targets
cargo build --locked --example config-parity-probe
npm ci --ignore-scripts --prefix tests/nestjs-parity
python3 tests/nestjs-parity/check.py target/debug/examples/config-parity-probe
```

The differential check boots real NestJS and Rust application contexts using
the same dotenv fixture and compares ConfigService results. It expects the
documented difference for process-wide dotenv assignments.

## Releases

After a version bump in `Cargo.toml` and `Cargo.lock`, merging to `main` runs
CI before publishing the new version to crates.io. Only the upstream `main`
can publish; an existing version is skipped. Maintainers can rerun the release
from **Actions → Publish Config to crates.io → Run workflow**.

The crate's Trusted Publishing entry must point to `nestrust/nestrs-config`,
workflow `release.yml`, with the environment left blank. No long-lived token
is needed.

### Import ConfigModule by type

A feature can use `#[Module(imports = [ConfigModule])]` and inject
`Arc<ConfigService>` in its constructor. With one configured root, this
returns that application's existing service, even if the root did not
export ConfigService globally. Without a configured root, the static module
supplies an application-local default service (no `.env` auto-loading).
Keep `for_root` / `for_root_async` to configure the root and `for_feature`
to register a namespace. An application with multiple scoped configuration
roots should import the desired configured root explicitly instead of using
a bare import to select between them.
