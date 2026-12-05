use cookieconsent::CookieConsentServiceProvider;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(CookieConsentServiceProvider);
        })
}

#[allow(dead_code)]
pub fn create() -> Application {
    configure().create()
}

/// A test application with an isolated in-memory SQLite database, migrated from the package's migrations.
#[allow(dead_code)]
pub fn configure_database() -> ApplicationBuilder {
    configure()
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .refresh_database()
}
