mod common;

use cookieconsent::{Consent, CookieConsentConfig, RequireConsent};
use laravel::cookie::EncryptCookies;
use laravel::foundation::ApplicationBuilder;
use laravel::http::Request;
use laravel::testing::prelude::*;
use serde_json::json;

const ENCODED: &str = "%7B%22categories%22%3A%5B%22necessary%22%2C%22analytics%22%5D%2C%22revision%22%3A0%7D";

fn host(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder
        .with_views(|views, _| {
            views.namespace("test", "tests/views");
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/categories", async |request: Request| {
                    Consent::of(&request).categories().join(",")
                });
                route.get("/consent-view", async || view("test::consent", ()));
                route
                    .get("/stats", async || "stats")
                    .middleware(RequireConsent::category("analytics"));
                route
                    .get("/ads", async || "ads")
                    .middleware(RequireConsent::category("marketing"));
            });
        })
}

#[laravel::test]
async fn the_plaintext_cookie_survives_cookie_encryption() {
    let app = host(common::configure()).create();
    app.get("/categories")
        .header("cookie", format!("cc_cookie={ENCODED}"))
        .await
        .assert_ok()
        .assert_see("necessary,analytics");
}

#[laravel::test]
async fn it_also_works_when_the_app_excludes_the_cookie_itself() {
    let app = host(common::configure().with_middleware(|middleware, _| {
        middleware.replace(EncryptCookies::except(["theme"]));
    }))
    .create();
    app.get("/categories")
        .header("cookie", format!("theme=dark; cc_cookie={ENCODED}"))
        .await
        .assert_ok()
        .assert_see("necessary,analytics");
}

#[laravel::test]
async fn a_renamed_cookie_is_read() {
    let app = host(common::configure().with_config(|config, _| {
        config.section_mut::<CookieConsentConfig>().cookie.name = "consent".to_owned();
    }))
    .create();
    app.get("/categories")
        .header("cookie", format!("cc_cookie=x; consent={ENCODED}"))
        .await
        .assert_see("necessary,analytics");
}

#[laravel::test]
async fn no_cookie_or_garbage_means_no_consent() {
    let app = host(common::configure()).create();
    assert_eq!(app.get("/categories").await.text(), "");
    assert_eq!(
        app.get("/categories")
            .header("cookie", "cc_cookie=%7Bnot-json")
            .await
            .text(),
        ""
    );
    assert_eq!(
        app.get("/categories")
            .header("cookie", "cc_cookie=%5B1%5D")
            .await
            .text(),
        ""
    );
}

#[laravel::test]
async fn require_consent_blocks_until_the_category_is_accepted() {
    let app = host(common::configure()).create();

    app.get("/stats").await.assert_status(403);
    app.get("/stats")
        .header("cookie", format!("cc_cookie={ENCODED}"))
        .await
        .assert_ok();
    app.get("/ads")
        .header("cookie", format!("cc_cookie={ENCODED}"))
        .await
        .assert_status(403);
}

#[laravel::test]
async fn the_consent_template_function_reads_this_request_only() {
    let app = host(common::configure()).create();

    let with = app
        .get("/consent-view")
        .header("cookie", format!("cc_cookie={ENCODED}"))
        .await;
    assert!(with.text().contains("ANALYTICS-ON"), "{}", with.text());

    let without = app.get("/consent-view").await;
    assert!(without.text().contains("ANALYTICS-OFF"), "{}", without.text());
}

#[test]
fn plain_json_cookies_parse_too() {
    let consent = Consent::from_cookie(r#"{"categories":["necessary"]}"#);
    assert!(consent.has("necessary"));
    assert!(!consent.has("analytics"));
    assert_eq!(consent.cookie().unwrap()["categories"], json!(["necessary"]));
}

#[test]
fn non_string_categories_are_ignored() {
    let consent = Consent::from_cookie(r#"{"categories":["necessary", 3, null]}"#);
    assert_eq!(consent.categories(), ["necessary"]);
}

#[test]
fn accept_type_compares_against_configured_categories() {
    let config = CookieConsentConfig::default();

    assert_eq!(Consent::default().accept_type(&config), None);
    assert_eq!(
        Consent::from_cookie(r#"{"categories":["necessary","analytics"]}"#).accept_type(&config),
        Some("all")
    );
    assert_eq!(
        Consent::from_cookie(r#"{"categories":["necessary"]}"#).accept_type(&config),
        Some("necessary")
    );

    let mut three = CookieConsentConfig::default();
    three.options["categories"]["marketing"] = json!({});
    assert_eq!(
        Consent::from_cookie(r#"{"categories":["necessary","analytics"]}"#).accept_type(&three),
        Some("custom")
    );
}
