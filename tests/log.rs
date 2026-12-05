mod common;

use cookieconsent::{ConsentLog, CookieConsentConfig, IpCapture, LinkUsers, LoggingConfig, RateLimit};
use laravel::auth::{Authenticatable, RememberToken};
use laravel::container::Registrar;
use laravel::foundation::{ApplicationBuilder, ServiceProvider};
use laravel::hash::PasswordHash;
use laravel::http::middleware::Throttle;
use laravel::model::{create, model, update};
use laravel::prelude::*;
use laravel::testing::prelude::*;

laravel::db::migrations!(fn user_migrations = "tests/migrations");

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
}

/// A host-app route with the same throttle as the log route's configured limit.
struct HostRoutes;

impl ServiceProvider for HostRoutes {
    fn register(&self, app: &mut Registrar) {
        app.routing().web(|route| {
            route
                .get("/host", async || "ok")
                .middleware(Throttle::per(2, 1.minutes()));
        });
    }
}

fn with_users(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder.with_migrations(user_migrations()).with_auth(|auth, _| {
        auth.session::<laravel::model::Users<User>>();
    })
}

fn create_with_users() -> Application {
    with_users(builder(|logging| logging.rate_limit = None))
        .with_providers(|providers| {
            providers.add(LinkUsers::<User>::new());
        })
        .create()
}

fn create_unlinked_with_users() -> Application {
    with_users(builder(|logging| logging.rate_limit = None)).create()
}

fn create_with_link_user_off() -> Application {
    with_users(builder(|logging| {
        logging.rate_limit = None;
        logging.link_user = false;
    }))
    .with_providers(|providers| {
        providers.add(LinkUsers::<User>::new());
    })
    .create()
}

fn create_with_host_routes() -> Application {
    builder(|logging| {
        logging.rate_limit = Some(RateLimit {
            attempts: 2,
            per_minutes: 1,
        });
    })
    .with_providers(|providers| {
        providers.add(HostRoutes);
    })
    .create()
}

async fn make_user() -> User {
    create!(User {
        name: "Ada",
        email: "ada@example.test",
        password: "password",
    })
    .await
    .expect("the user is created")
}

fn app_with(change: impl FnOnce(&mut LoggingConfig) + 'static) -> Application {
    builder(change).create()
}

fn builder(change: impl FnOnce(&mut LoggingConfig) + 'static) -> ApplicationBuilder {
    common::configure_database().with_config(move |config, _| {
        change(&mut config.section_mut::<CookieConsentConfig>().logging);
    })
}

fn create() -> Application {
    app_with(|logging| logging.rate_limit = None)
}

fn consent() -> serde_json::Value {
    json!({
        "action": "first_consent",
        "consentId": "abc123",
        "revision": 0,
        "acceptType": "custom",
        "acceptedCategories": ["necessary", "analytics"],
        "rejectedCategories": [],
        "acceptedServices": { "analytics": ["ga"] },
        "languageCode": "en",
        "payload": { "cookie": true },
        "idempotencyKey": "key-1",
    })
}

#[laravel::test(app = create)]
async fn a_decision_is_stored(app: Application) {
    app.post("/cookie-consent/log")
        .header("user-agent", "TestBrowser/1.0")
        .json(consent())
        .await
        .assert_status(201)
        .assert_json(json!({ "ok": true }));

    app.assert_database_count("consent_logs", 1).await;
    app.assert_database_has(
        "consent_logs",
        json!({
            "consent_id": "abc123",
            "action": "first_consent",
            "accept_type": "custom",
            "revision": 0,
            "language_code": "en",
            "ip_address": "127.0.0.1",
            "user_agent": "TestBrowser/1.0",
            "idempotency_key": "key-1",
            "user_id": null,
        }),
    )
    .await;
}

#[laravel::test(app = create)]
async fn a_repeated_idempotency_key_is_a_duplicate(app: Application) {
    app.post("/cookie-consent/log").json(consent()).await.assert_status(201);
    app.post("/cookie-consent/log")
        .json(consent())
        .await
        .assert_status(200)
        .assert_json(json!({ "ok": true, "duplicate": true }));

    app.assert_database_count("consent_logs", 1).await;
}

#[laravel::test(app = create)]
async fn invalid_input_is_rejected(app: Application) {
    let mut bad_action = consent();
    bad_action["action"] = json!("explode");

    app.post("/cookie-consent/log")
        .json(bad_action)
        .await
        .assert_status(422)
        .assert_invalid(&["action"]);

    let mut bad_category = consent();
    bad_category["acceptedCategories"] = json!(["necessary", "bogus"]);

    app.post("/cookie-consent/log")
        .json(bad_category)
        .await
        .assert_status(422)
        .assert_invalid(&["acceptedCategories.1"]);

    app.post("/cookie-consent/log")
        .json(json!({ "action": "change" }))
        .await
        .assert_status(422);

    app.assert_database_empty("consent_logs").await;
}

#[laravel::test(app = create)]
async fn oversize_bodies_get_413(app: Application) {
    let mut big = consent();
    big["payload"] = json!({ "padding": "x".repeat(20_000) });

    app.post("/cookie-consent/log").json(big).await.assert_status(413);
    app.assert_database_empty("consent_logs").await;
}

#[laravel::test(app = create)]
async fn only_json_is_accepted(app: Application) {
    app.post("/cookie-consent/log")
        .form([("action", "change")])
        .await
        .assert_status(415);
    app.post("/cookie-consent/log")
        .header("content-type", "text/plain")
        .body("hello")
        .await
        .assert_status(415);
}

#[laravel::test]
async fn csrf_is_required_by_default() {
    let app = app_with(|logging| logging.rate_limit = None);

    app.post("/cookie-consent/log")
        .header("sec-fetch-site", "cross-site")
        .json(consent())
        .await
        .assert_status(419);

    app.assert_database_empty("consent_logs").await;
}

#[laravel::test]
async fn a_token_in_the_json_body_or_header_passes_csrf() {
    let app = app_with(|logging| logging.rate_limit = None);
    let mut body = consent();
    body["_token"] = json!("session-token");

    app.post("/cookie-consent/log")
        .header("sec-fetch-site", "cross-site")
        .with_session(json!({ "_token": "session-token" }))
        .json(body)
        .await
        .assert_status(201);

    let mut other = consent();
    other["idempotencyKey"] = json!("key-2");

    app.post("/cookie-consent/log")
        .header("sec-fetch-site", "cross-site")
        .header("x-csrf-token", "session-token")
        .with_session(json!({ "_token": "session-token" }))
        .json(other)
        .await
        .assert_status(201);
}

#[laravel::test]
async fn csrf_can_be_turned_off() {
    let app = app_with(|logging| {
        logging.csrf = false;
        logging.rate_limit = None;
    });

    app.post("/cookie-consent/log")
        .header("sec-fetch-site", "cross-site")
        .json(consent())
        .await
        .assert_status(201);
}

#[laravel::test]
async fn hashed_ips_are_sha256_of_ip_then_salt() {
    let app = app_with(|logging| {
        logging.capture_ip = IpCapture::Hashed;
        logging.ip_hash_salt = Some("pepper".to_owned());
        logging.rate_limit = None;
    });

    app.post("/cookie-consent/log").json(consent()).await.assert_status(201);

    // sha256("127.0.0.1pepper"), computed independently of the package.
    let expected = {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(b"127.0.0.1pepper"))
    };
    app.assert_database_has("consent_logs", json!({ "ip_address": expected }))
        .await;
}

#[laravel::test]
async fn ip_and_user_agent_capture_can_be_turned_off() {
    let app = app_with(|logging| {
        logging.capture_ip = IpCapture::Off;
        logging.capture_user_agent = false;
        logging.rate_limit = None;
    });

    app.post("/cookie-consent/log")
        .header("user-agent", "TestBrowser/1.0")
        .json(consent())
        .await
        .assert_status(201);

    app.assert_database_has("consent_logs", json!({ "ip_address": null, "user_agent": null }))
        .await;
}

#[laravel::test]
async fn the_policy_version_is_stored() {
    let app = app_with(|logging| {
        logging.policy_version = Some("2026-01".to_owned());
        logging.rate_limit = None;
    });

    app.post("/cookie-consent/log").json(consent()).await.assert_status(201);
    app.assert_database_has("consent_logs", json!({ "policy_version": "2026-01" }))
        .await;
}

#[laravel::test]
async fn disabled_logging_registers_no_route() {
    let app = app_with(|logging| logging.enabled = false);

    app.post("/cookie-consent/log").json(consent()).await.assert_status(404);
}

#[laravel::test]
async fn the_rate_limit_returns_429() {
    let app = app_with(|logging| {
        logging.rate_limit = Some(RateLimit {
            attempts: 2,
            per_minutes: 1,
        });
    });

    for key in ["a", "b"] {
        let mut body = consent();
        body["idempotencyKey"] = json!(key);
        app.post("/cookie-consent/log").json(body).await.assert_status(201);
    }

    app.post("/cookie-consent/log").json(consent()).await.assert_status(429);
}

#[laravel::test(app = create_with_users)]
async fn link_users_stores_the_authenticated_user_id(app: Application) {
    let user = make_user().await;

    app.post("/cookie-consent/log")
        .acting_as(&user)
        .json(consent())
        .await
        .assert_status(201);

    app.assert_database_has("consent_logs", json!({ "user_id": user.id.to_string() }))
        .await;
}

#[laravel::test(app = create_with_users)]
async fn link_users_leaves_guests_unlinked(app: Application) {
    app.post("/cookie-consent/log").json(consent()).await.assert_status(201);

    app.assert_database_has("consent_logs", json!({ "user_id": null }))
        .await;
}

#[laravel::test(app = create_with_users)]
async fn a_raw_session_id_without_a_matching_user_is_not_linked(app: Application) {
    app.post("/cookie-consent/log")
        .with_session(json!({ "_auth.web.id": 4242 }))
        .json(consent())
        .await
        .assert_status(201);

    app.assert_database_has("consent_logs", json!({ "user_id": null }))
        .await;
}

#[laravel::test(app = create_unlinked_with_users)]
async fn without_link_users_the_user_id_stays_null(app: Application) {
    let user = make_user().await;

    app.post("/cookie-consent/log")
        .acting_as(&user)
        .json(consent())
        .await
        .assert_status(201);

    app.assert_database_has("consent_logs", json!({ "user_id": null }))
        .await;
}

#[laravel::test(app = create_with_link_user_off)]
async fn link_user_false_overrides_the_provider(app: Application) {
    let user = make_user().await;

    app.post("/cookie-consent/log")
        .acting_as(&user)
        .json(consent())
        .await
        .assert_status(201);

    app.assert_database_has("consent_logs", json!({ "user_id": null }))
        .await;
}

#[laravel::test(app = create)]
async fn the_payload_must_be_an_object_or_a_list(app: Application) {
    for bad in [json!("text"), json!(7), json!(null), json!(true), json!({}), json!([])] {
        let mut body = consent();
        body["payload"] = bad;
        app.post("/cookie-consent/log")
            .json(body)
            .await
            .assert_status(422)
            .assert_invalid(&["payload"]);
    }

    let mut missing = consent();
    missing.as_object_mut().expect("an object").remove("payload");
    app.post("/cookie-consent/log")
        .json(missing)
        .await
        .assert_status(422)
        .assert_invalid(&["payload"]);

    app.assert_database_empty("consent_logs").await;

    let mut list = consent();
    list["payload"] = json!([1, 2]);
    app.post("/cookie-consent/log").json(list).await.assert_status(201);
}

#[laravel::test(app = create)]
async fn service_names_are_limited_to_64_characters(app: Application) {
    let mut body = consent();
    body["acceptedServices"] = json!({ "analytics": ["x".repeat(65)] });

    app.post("/cookie-consent/log")
        .json(body)
        .await
        .assert_status(422)
        .assert_invalid(&["acceptedServices.analytics.0"]);

    let mut ok = consent();
    ok["acceptedServices"] = json!({ "analytics": ["x".repeat(64)] });
    app.post("/cookie-consent/log").json(ok).await.assert_status(201);
}

#[laravel::test(app = create_with_host_routes)]
async fn the_log_throttle_has_its_own_bucket(app: Application) {
    app.get("/host").await.assert_ok();
    app.get("/host").await.assert_ok();
    app.get("/host").await.assert_status(429);

    app.post("/cookie-consent/log").json(consent()).await.assert_status(201);
}

#[laravel::test(app = create)]
async fn a_json_look_alike_content_type_is_rejected(app: Application) {
    app.post("/cookie-consent/log")
        .header("content-type", "text/plain;x=json")
        .body(consent().to_string())
        .await
        .assert_status(415);

    app.post("/cookie-consent/log")
        .header("content-type", "application/vnd.api+json; charset=utf-8")
        .body(consent().to_string())
        .await
        .assert_status(201);
}

#[laravel::test(app = create)]
async fn the_stored_row_keeps_what_was_sent(app: Application) {
    app.post("/cookie-consent/log").json(consent()).await.assert_status(201);

    let log = ConsentLog::query().first().await.expect("query").expect("a row");
    let hash = log.policy_hash.expect("a policy hash");
    assert_eq!(hash.len(), 64);
    assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(
        log.accepted_services.expect("services").0["analytics"],
        vec!["ga".to_owned()]
    );
    assert_eq!(log.payload, json!({ "cookie": true }));
}

#[laravel::test(app = create)]
async fn the_user_agent_is_cut_at_1000_characters(app: Application) {
    // The test client rejects non-ASCII header values, so a multibyte agent cannot be sent.
    let agent = "a".repeat(1100);

    app.post("/cookie-consent/log")
        .header("user-agent", agent.as_str())
        .json(consent())
        .await
        .assert_status(201);

    let log = ConsentLog::query().first().await.expect("query").expect("a row");
    assert_eq!(log.user_agent.expect("an agent"), "a".repeat(1000));
}

#[laravel::test(app = create)]
async fn updating_a_consent_log_is_rejected(app: Application) {
    app.post("/cookie-consent/log").json(consent()).await.assert_status(201);

    let mut log = ConsentLog::query().first().await.expect("query").expect("a row");
    let result = update!(log { revision: 9 }).await;

    assert!(result.is_err(), "append-only logs must reject updates");
    app.assert_database_has("consent_logs", json!({ "revision": 0 })).await;
}
