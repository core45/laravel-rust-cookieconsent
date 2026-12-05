//! Cookie consent for Laravel for Rust: the orestbida cookieconsent banner, a server-side
//! consent reader and middleware, and an append-only consent log.

mod commands;
mod config;
mod consent;
mod log;
pub mod render;
#[cfg(feature = "minijinja")]
mod templates;
mod translations;

pub use config::{
    CookieConsentConfig, CookieSettings, IframeManagerConfig, IpCapture, LoggingConfig, OverrideMode, RateLimit,
    TranslationsMode,
};
pub use consent::{CaptureConsentCookie, Consent, RequireConsent, ShareConsent};
pub use log::{ConsentLog, LinkUsers};
pub use render::{policy_hash, regex, run_config, use_locale};
pub use translations::{Group, Translations, bundled_locales};

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

/// Registers the package. Add it in the application's `src/app.rs`:
///
/// ```ignore
/// Application::configure()
///     .with_providers(|providers| {
///         providers.add(cookieconsent::CookieConsentServiceProvider);
///     })
/// ```
pub struct CookieConsentServiceProvider;

impl ServiceProvider for CookieConsentServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.routing().assets("cookieconsent", laravel::embed!("public"));

        let config = app.config().section::<CookieConsentConfig>().clone();

        app.middleware()
            .prepend(CaptureConsentCookie::new(config.cookie.name.clone()));
        app.middleware().web(|web| {
            web.append(ShareConsent);
        });
        app.singleton(async |app| Ok(Translations::new(app.config().section::<CookieConsentConfig>())));

        #[cfg(feature = "minijinja")]
        templates::register(
            app.views(),
            std::sync::Arc::new(config.clone()),
            std::sync::Arc::new(Translations::new(&config)),
        );
        log::register(app, &config);
        commands::register(app, &config);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let problems = app.config().section::<CookieConsentConfig>().problems();
        if problems.is_empty() {
            return Ok(());
        }

        Err(laravel::abort_with(
            500,
            format!("Invalid cookie consent configuration: {}.", problems.join("; ")),
        ))
    }
}
