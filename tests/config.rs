mod common;

use cookieconsent::{CookieConsentConfig, IpCapture, RateLimit};
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test(app = common::create)]
async fn defaults_match_the_php_package(app: Application) {
    let config = app.config().section::<CookieConsentConfig>();

    assert_eq!(config.cookie.name, "cc_cookie");
    assert_eq!(config.cookie.expires_after_days, 182);
    assert_eq!(config.options["mode"], "opt-in");
    assert_eq!(config.options["revision"], 0);
    assert_eq!(config.options["categories"]["necessary"]["readOnly"], true);
    assert!(config.logging.enabled);
    assert!(config.logging.csrf);
    assert_eq!(config.logging.capture_ip, IpCapture::Raw);
    assert_eq!(
        config.logging.rate_limit,
        Some(RateLimit {
            attempts: 30,
            per_minutes: 1
        })
    );
    assert_eq!(config.cookie.domain, None);
    assert!(!config.defer_assets);
    assert!(!config.iframemanager.enabled);
}

#[laravel::test]
async fn the_ip_salt_comes_from_the_environment() {
    let app = common::configure().with_env("COOKIECONSENT_IP_SALT", "pepper").create();

    assert_eq!(
        app.config()
            .section::<CookieConsentConfig>()
            .logging
            .ip_hash_salt
            .as_deref(),
        Some("pepper")
    );
}

#[laravel::test]
async fn the_application_can_override_fields() {
    let app = common::configure()
        .with_config(|config, _| {
            let section = config.section_mut::<CookieConsentConfig>();
            section.defer_assets = true;
            section.options["revision"] = json!(3);
        })
        .create();
    app.boot().await.expect("the application should boot");

    let config = app.config().section::<CookieConsentConfig>();
    assert!(config.defer_assets);
    assert_eq!(config.options["revision"], 3);
    assert_eq!(config.cookie.name, "cc_cookie");
}

async fn boot_error(change: impl Fn(&mut CookieConsentConfig) + Send + Sync + 'static) -> String {
    common::configure()
        .with_config(move |config, _| change(config.section_mut::<CookieConsentConfig>()))
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[laravel::test]
async fn hashed_ips_without_a_salt_stop_the_boot() {
    let error = boot_error(|config| config.logging.capture_ip = IpCapture::Hashed).await;
    assert!(error.contains("COOKIECONSENT_IP_SALT"), "{error}");
}

#[laravel::test]
async fn options_must_be_an_object_without_cookie() {
    let error = boot_error(|config| config.options = json!(["not", "an", "object"])).await;
    assert!(error.contains("must be a JSON object"), "{error}");

    let error = boot_error(|config| config.options["cookie"] = json!({ "name": "x" })).await;
    assert!(error.contains("must not set `cookie`"), "{error}");
}

#[laravel::test]
async fn a_zero_rate_limit_stops_the_boot() {
    let error = boot_error(|config| {
        config.logging.rate_limit = Some(RateLimit {
            attempts: 0,
            per_minutes: 1,
        })
    })
    .await;
    assert!(error.contains("rate_limit"), "{error}");
}

#[test]
fn unset_cookie_attributes_are_left_to_the_browser() {
    let mut cookie = cookieconsent::CookieSettings::default();
    assert_eq!(
        serde_json::to_value(&cookie).unwrap(),
        json!({ "name": "cc_cookie", "expiresAfterDays": 182 })
    );

    cookie.same_site = Some("Strict".to_owned());
    assert_eq!(serde_json::to_value(&cookie).unwrap()["sameSite"], "Strict");
}

#[laravel::test]
async fn an_empty_cookie_name_stops_the_boot() {
    let error = boot_error(|config| config.cookie.name = " ".to_owned()).await;
    assert!(error.contains("cookie.name"), "{error}");
}
