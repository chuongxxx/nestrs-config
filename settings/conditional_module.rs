//! Port scaffold for upstream `lib/conditional.module.ts`.
//!
//! Upstream `ConditionalModule.registerWhen()` integrates with Nest dynamic
//! modules and async readiness promises. Rust exposes explicit metadata and a
//! synchronous readiness check because this crate has no decorators,
//! reflection, or runtime DI container.

use std::{
    env,
    error::Error,
    fmt,
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
    thread,
    time::{Duration, Instant},
};

use crate::settings::config_module::{ConfigModule, DynamicModule, ModuleImport};

type ConditionPredicate = dyn Fn(&[(String, String)]) -> bool + Send + Sync;

/// Options accepted by `ConditionalModule::register_when`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConditionalModuleOptions {
    pub timeout: Duration,
    pub debug: bool,
}

impl Default for ConditionalModuleOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(5_000),
            debug: true,
        }
    }
}

/// Condition equivalent to upstream `string | ((env) => boolean)`.
pub enum Condition {
    EnvKey(String),
    Predicate(Box<ConditionPredicate>),
}

impl From<&str> for Condition {
    fn from(value: &str) -> Self {
        Self::EnvKey(value.to_string())
    }
}

impl From<String> for Condition {
    fn from(value: String) -> Self {
        Self::EnvKey(value)
    }
}

/// Public API equivalent of upstream `ConditionalModule`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConditionalModule;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionalModuleTimeout {
    /// Name of the dynamic module whose conditional registration timed out.
    pub module_name: String,
    /// Timeout copied from upstream `ConditionalModuleOptions.timeout`.
    pub timeout: Duration,
}

impl ConditionalModuleTimeout {
    /// Formats the upstream timeout error message.
    #[must_use]
    pub fn message(&self) -> String {
        format!(
            "Nest was not able to resolve the config variables within {} milliseconds. Bause of this, the ConditionalModule was not able to determine if {} should be registered or not",
            self.timeout.as_millis(),
            self.module_name
        )
    }
}

impl fmt::Display for ConditionalModuleTimeout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl Error for ConditionalModuleTimeout {}

impl ConditionalModule {
    /// Registers `module` only when `condition` evaluates to true.
    ///
    /// This synchronous scaffold observes `ConfigModule::env_variables_loaded`.
    /// Timeout waiting will be wired to async runtime primitives when the final
    /// Nest module model lands.
    #[must_use]
    pub fn register_when(
        module: DynamicModule,
        condition: impl Into<Condition>,
        options: Option<ConditionalModuleOptions>,
    ) -> DynamicModule {
        Self::try_register_when(module, condition, options)
            .unwrap_or_else(|error| panic!("{error}"))
    }

    /// Fallible synchronous variant that waits up to `timeout` for
    /// `ConfigModule::for_root` to finish. Upstream awaits a promise; this Rust
    /// port uses a short sleep loop until the final async module runtime lands.
    pub fn try_register_when(
        module: DynamicModule,
        condition: impl Into<Condition>,
        options: Option<ConditionalModuleOptions>,
    ) -> Result<DynamicModule, ConditionalModuleTimeout> {
        let options = options.unwrap_or_default();
        let module_name = module.module.to_string();
        wait_for_env_variables_loaded(module_name.clone(), options.timeout)?;

        Ok(evaluate_module(module, condition.into(), options.debug))
    }

    /// Async-friendly variant of [`ConditionalModule::register_when`].
    ///
    /// Upstream awaits `ConfigModule.envVariablesLoaded`. This Rust future
    /// polls the same readiness flag and schedules tiny std-thread wakeups, so
    /// callers can await it from any executor without enabling Tokio runtime
    /// or timer features in this crate.
    pub async fn register_when_async(
        module: DynamicModule,
        condition: impl Into<Condition>,
        options: Option<ConditionalModuleOptions>,
    ) -> DynamicModule {
        Self::try_register_when_async(module, condition, options)
            .await
            .unwrap_or_else(|error| panic!("{error}"))
    }

    /// Fallible async-friendly variant that waits for ConfigModule readiness
    /// without blocking the executor thread.
    pub async fn try_register_when_async(
        module: DynamicModule,
        condition: impl Into<Condition>,
        options: Option<ConditionalModuleOptions>,
    ) -> Result<DynamicModule, ConditionalModuleTimeout> {
        let options = options.unwrap_or_default();
        let module_name = module.module.to_string();
        EnvVariablesLoadedFuture::new(module_name, options.timeout).await?;

        Ok(evaluate_module(module, condition.into(), options.debug))
    }
}

fn wait_for_env_variables_loaded(
    module_name: String,
    timeout: Duration,
) -> Result<(), ConditionalModuleTimeout> {
    let deadline = Instant::now() + timeout;
    while !env_variables_ready() {
        if Instant::now() >= deadline {
            return Err(ConditionalModuleTimeout {
                module_name,
                timeout,
            });
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

fn evaluate_module(module: DynamicModule, condition: Condition, debug: bool) -> DynamicModule {
    let module_name = module.module.to_string();
    let env_snapshot: Vec<(String, String)> = env::vars().collect();
    let condition_description = condition_description(&condition);
    let evaluation = match condition {
        Condition::EnvKey(key) => env_snapshot
            .iter()
            .find(|(env_key, _)| env_key == &key)
            .is_none_or(|(_, value)| value.to_lowercase() != "false"),
        Condition::Predicate(predicate) => predicate(&env_snapshot),
    };

    let mut imports = Vec::new();
    let mut exports = Vec::new();
    if evaluation {
        exports.push(module.module.to_string());
        imports.push(ModuleImport::Dynamic(Box::new(module)));
    } else if debug {
        debug_skipped_registration(&condition_description, &module_name);
    }

    DynamicModule {
        module: "ConditionalModule",
        global: false,
        imports,
        providers: Vec::new(),
        exports,
    }
}

struct EnvVariablesLoadedFuture {
    module_name: String,
    timeout: Duration,
    deadline: Instant,
    wake_scheduled: Arc<AtomicBool>,
}

impl EnvVariablesLoadedFuture {
    fn new(module_name: String, timeout: Duration) -> Self {
        Self {
            module_name,
            timeout,
            deadline: Instant::now() + timeout,
            wake_scheduled: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Future for EnvVariablesLoadedFuture {
    type Output = Result<(), ConditionalModuleTimeout>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        if env_variables_ready() {
            return Poll::Ready(Ok(()));
        }

        let now = Instant::now();
        if now >= self.deadline {
            return Poll::Ready(Err(ConditionalModuleTimeout {
                module_name: self.module_name.clone(),
                timeout: self.timeout,
            }));
        }

        if !self.wake_scheduled.swap(true, Ordering::SeqCst) {
            let waker = context.waker().clone();
            let wake_scheduled = Arc::clone(&self.wake_scheduled);
            let sleep_for = (self.deadline - now).min(Duration::from_millis(1));
            thread::spawn(move || {
                thread::sleep(sleep_for);
                wake_scheduled.store(false, Ordering::SeqCst);
                waker.wake();
            });
        }

        Poll::Pending
    }
}

fn condition_description(condition: &Condition) -> String {
    match condition {
        Condition::EnvKey(key) => format!("env[{key:?}]?.toLowerCase() !== 'false'"),
        Condition::Predicate(_) => "<predicate condition>".to_string(),
    }
}

fn debug_skipped_registration(condition: &str, module_name: &str) {
    let _message =
        format!("{condition} evaluated to false. Skipping the registration of {module_name}");
    // Logger integration belongs to the final Nest runtime. Keeping this
    // placeholder preserves the upstream debug branch without producing test
    // output from a crate-level logging dependency.
}

#[cfg(not(test))]
fn env_variables_ready() -> bool {
    ConfigModule::env_variables_loaded()
}

#[cfg(test)]
fn env_variables_ready() -> bool {
    TEST_ENV_VARIABLES_READY.with(|override_value| {
        override_value
            .borrow()
            .unwrap_or_else(ConfigModule::env_variables_loaded)
    })
}

#[cfg(test)]
thread_local! {
    static TEST_ENV_VARIABLES_READY: std::cell::RefCell<Option<bool>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct EnvVariablesReadyOverride(Option<bool>);

#[cfg(test)]
impl Drop for EnvVariablesReadyOverride {
    fn drop(&mut self) {
        TEST_ENV_VARIABLES_READY.with(|override_value| {
            *override_value.borrow_mut() = self.0;
        });
    }
}

#[cfg(test)]
fn set_env_variables_ready_for_test(value: bool) -> EnvVariablesReadyOverride {
    TEST_ENV_VARIABLES_READY.with(|override_value| {
        let previous = override_value.replace(Some(value));
        EnvVariablesReadyOverride(previous)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::config_module::{ConfigModuleOptions, ProviderDefinition};
    use std::{
        sync::{Arc, Condvar, Mutex},
        task::{Wake, Waker},
    };

    #[test]
    fn timeout_errors_when_env_variables_are_not_ready() {
        let _ready = set_env_variables_ready_for_test(false);
        let timeout = Duration::from_millis(0);

        let error = ConditionalModule::try_register_when(
            candidate_module("SlowModule"),
            Condition::Predicate(Box::new(|_| {
                panic!("condition should not run before readiness")
            })),
            Some(ConditionalModuleOptions {
                timeout,
                debug: false,
            }),
        )
        .unwrap_err();

        assert_eq!(error.module_name, "SlowModule");
        assert_eq!(error.timeout, timeout);
        assert_eq!(
            error.to_string(),
            "Nest was not able to resolve the config variables within 0 milliseconds. Bause of this, the ConditionalModule was not able to determine if SlowModule should be registered or not"
        );
    }

    #[test]
    #[should_panic(
        expected = "Nest was not able to resolve the config variables within 0 milliseconds"
    )]
    fn register_when_panics_on_timeout_like_upstream_throw() {
        let _ready = set_env_variables_ready_for_test(false);

        let _ = ConditionalModule::register_when(
            candidate_module("PanicModule"),
            "CONDITIONAL_MODULE_TIMEOUT",
            Some(ConditionalModuleOptions {
                timeout: Duration::from_millis(0),
                debug: false,
            }),
        );
    }

    #[test]
    fn zero_timeout_succeeds_when_env_variables_are_already_ready() {
        let _ready = set_env_variables_ready_for_test(true);
        set_env("CONDITIONAL_MODULE_READY", "true");

        let module = ConditionalModule::try_register_when(
            candidate_module("ReadyModule"),
            "CONDITIONAL_MODULE_READY",
            Some(ConditionalModuleOptions {
                timeout: Duration::from_millis(0),
                debug: false,
            }),
        )
        .unwrap();

        assert_eq!(module.exports, vec!["ReadyModule".to_string()]);

        remove_env("CONDITIONAL_MODULE_READY");
    }

    #[test]
    fn async_register_when_succeeds_when_env_variables_are_ready() {
        let _ready = set_env_variables_ready_for_test(true);
        set_env("CONDITIONAL_MODULE_ASYNC_READY", "true");

        let module = block_on(ConditionalModule::try_register_when_async(
            candidate_module("AsyncReadyModule"),
            "CONDITIONAL_MODULE_ASYNC_READY",
            Some(ConditionalModuleOptions {
                timeout: Duration::from_millis(0),
                debug: false,
            }),
        ))
        .unwrap();

        assert_eq!(module.exports, vec!["AsyncReadyModule".to_string()]);

        remove_env("CONDITIONAL_MODULE_ASYNC_READY");
    }

    #[test]
    fn async_register_when_times_out_before_evaluating_condition() {
        let _ready = set_env_variables_ready_for_test(false);

        let error = block_on(ConditionalModule::try_register_when_async(
            candidate_module("AsyncSlowModule"),
            Condition::Predicate(Box::new(|_| {
                panic!("async condition should not run before readiness")
            })),
            Some(ConditionalModuleOptions {
                timeout: Duration::from_millis(2),
                debug: false,
            }),
        ))
        .unwrap_err();

        assert_eq!(error.module_name, "AsyncSlowModule");
        assert_eq!(error.timeout, Duration::from_millis(2));
    }

    #[test]
    fn string_condition_is_true_when_key_is_missing_or_not_false() {
        ConfigModule::for_root(ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            ..Default::default()
        })
        .unwrap();
        remove_env("CONDITIONAL_MODULE_MISSING");
        set_env("CONDITIONAL_MODULE_TRUE", "yes");

        let missing = ConditionalModule::try_register_when(
            candidate_module("MissingModule"),
            "CONDITIONAL_MODULE_MISSING",
            None,
        )
        .unwrap();
        let present = ConditionalModule::try_register_when(
            candidate_module("PresentModule"),
            "CONDITIONAL_MODULE_TRUE",
            None,
        )
        .unwrap();

        assert_eq!(missing.imports.len(), 1);
        assert_eq!(present.imports.len(), 1);

        remove_env("CONDITIONAL_MODULE_TRUE");
    }

    #[test]
    fn env_key_missing_is_truthy() {
        let _ready = set_env_variables_ready_for_test(true);
        remove_env("CONDITIONAL_MODULE_MISSING_TRUTHY");

        let module = ConditionalModule::try_register_when(
            candidate_module("MissingTruthyModule"),
            "CONDITIONAL_MODULE_MISSING_TRUTHY",
            None,
        )
        .unwrap();

        assert_eq!(module.exports, vec!["MissingTruthyModule".to_string()]);
        assert_eq!(module.imports.len(), 1);
    }

    #[test]
    fn string_condition_is_false_only_for_case_insensitive_false() {
        ConfigModule::for_root(ConfigModuleOptions {
            ignore_env_file: true,
            ignore_env_vars: true,
            ..Default::default()
        })
        .unwrap();
        set_env("CONDITIONAL_MODULE_FALSE", "FALSE");

        let module = ConditionalModule::try_register_when(
            candidate_module("FalseModule"),
            "CONDITIONAL_MODULE_FALSE",
            None,
        )
        .unwrap();

        assert!(module.imports.is_empty());
        assert!(module.exports.is_empty());

        remove_env("CONDITIONAL_MODULE_FALSE");
    }

    #[test]
    fn false_string_skips_registration_without_debug() {
        let _ready = set_env_variables_ready_for_test(true);
        set_env("CONDITIONAL_MODULE_FALSE_SKIP", "false");

        let module = ConditionalModule::try_register_when(
            candidate_module("FalseSkipModule"),
            "CONDITIONAL_MODULE_FALSE_SKIP",
            Some(ConditionalModuleOptions {
                timeout: Duration::from_millis(5_000),
                debug: false,
            }),
        )
        .unwrap();

        assert!(module.imports.is_empty());
        assert!(module.exports.is_empty());

        remove_env("CONDITIONAL_MODULE_FALSE_SKIP");
    }

    #[test]
    fn predicate_condition_controls_registration() {
        let _ready = set_env_variables_ready_for_test(true);
        set_env("CONDITIONAL_MODULE_PREDICATE", "enabled");

        let module = ConditionalModule::try_register_when(
            candidate_module("PredicateModule"),
            Condition::Predicate(Box::new(|env| {
                env.iter()
                    .any(|(key, value)| key == "CONDITIONAL_MODULE_PREDICATE" && value == "enabled")
            })),
            None,
        )
        .unwrap();

        assert_eq!(module.exports, vec!["PredicateModule".to_string()]);
        assert_eq!(module.imports.len(), 1);

        remove_env("CONDITIONAL_MODULE_PREDICATE");
    }

    fn candidate_module(name: &'static str) -> DynamicModule {
        DynamicModule {
            module: name,
            global: false,
            imports: Vec::new(),
            providers: Vec::<ProviderDefinition>::new(),
            exports: Vec::new(),
        }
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

    struct TestWake {
        state: Arc<(Mutex<bool>, Condvar)>,
    }

    impl Wake for TestWake {
        fn wake(self: Arc<Self>) {
            let (notified, condvar) = &*self.state;
            *notified.lock().unwrap() = true;
            condvar.notify_one();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            let (notified, condvar) = &*self.state;
            *notified.lock().unwrap() = true;
            condvar.notify_one();
        }
    }

    fn block_on<F>(future: F) -> F::Output
    where
        F: Future,
    {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let waker = Waker::from(Arc::new(TestWake {
            state: Arc::clone(&state),
        }));
        let mut context = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);

        loop {
            match Future::poll(future.as_mut(), &mut context) {
                Poll::Ready(output) => return output,
                Poll::Pending => {
                    let (notified, condvar) = &*state;
                    let mut notified = notified.lock().unwrap();
                    while !*notified {
                        notified = condvar.wait(notified).unwrap();
                    }
                    *notified = false;
                }
            }
        }
    }
}
