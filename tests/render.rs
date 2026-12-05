mod common;

use cookieconsent::render::{self, IframeOptions, RequestContext};
use cookieconsent::{CookieConsentConfig, Translations, policy_hash, regex, run_config};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};

fn setup(change: impl FnOnce(&mut CookieConsentConfig)) -> (CookieConsentConfig, Translations) {
    let mut config = CookieConsentConfig::default();
    change(&mut config);
    let translations = Translations::new(&config);
    (config, translations)
}

#[test]
fn the_run_config_merges_options_cookie_and_the_active_translation() {
    let (config, translations) = setup(|_| {});
    let run = run_config(&config, &translations, "de");

    assert_eq!(run["mode"], "opt-in");
    assert_eq!(run["cookie"], json!({ "name": "cc_cookie", "expiresAfterDays": 182 }));
    assert_eq!(run["language"]["default"], "de");
    let locales: Vec<&String> = run["language"]["translations"].as_object().unwrap().keys().collect();
    assert_eq!(locales, ["de"]);
}

#[test]
fn unknown_locales_resolve_before_they_reach_the_banner() {
    let (config, translations) = setup(|_| {});
    let run = run_config(&config, &translations, "pt-BR");
    assert_eq!(run["language"]["default"], "pt");
    assert!(run["language"]["translations"]["pt"].is_object());

    let run = run_config(&config, &translations, "ja");
    assert_eq!(run["language"]["default"], "en");
}

#[test]
fn all_mode_sends_every_locale() {
    let (config, translations) = setup(|config| config.translations = cookieconsent::TranslationsMode::All);
    let run = run_config(&config, &translations, "en");
    assert_eq!(run["language"]["translations"].as_object().unwrap().len(), 22);
}

#[test]
fn sections_for_unconfigured_categories_are_dropped() {
    let (config, translations) = setup(|config| {
        config.options["categories"] = json!({ "necessary": { "enabled": true, "readOnly": true } });
    });
    let run = run_config(&config, &translations, "en");
    let sections = run["language"]["translations"]["en"]["preferencesModal"]["sections"]
        .as_array()
        .unwrap();

    assert_eq!(sections.len(), 2);
    assert!(sections[0].get("linkedCategory").is_none());
    assert_eq!(sections[1]["linkedCategory"], "necessary");
}

#[test]
fn a_custom_language_option_wins_over_the_generated_one() {
    let (config, translations) = setup(|config| {
        config.options["language"] = json!({ "default": "fr", "autoDetect": "browser" });
    });
    let run = run_config(&config, &translations, "en");

    assert_eq!(run["language"]["default"], "fr");
    assert_eq!(run["language"]["autoDetect"], "browser");
    assert!(run["language"]["translations"]["en"].is_object());
}

#[test]
fn regex_builds_the_reviver_sentinel() {
    assert_eq!(regex("^_ga", "i"), json!({ "__regex__": "^_ga", "flags": "i" }));
}

#[test]
fn the_policy_hash_is_stable_and_tracks_what_the_visitor_saw() {
    let (config, translations) = setup(|_| {});
    let hash = policy_hash(&config, &translations, "en");

    assert_eq!(hash.len(), 64);
    assert_eq!(hash, policy_hash(&config, &translations, "en"));
    assert_ne!(hash, policy_hash(&config, &translations, "de"));

    let (versioned, translations) = setup(|config| config.logging.policy_version = Some("2026-01".to_owned()));
    assert_ne!(hash, policy_hash(&versioned, &translations, "en"));
}

#[test]
fn canonical_json_sorts_keys_at_every_level() {
    assert_eq!(
        render::canonical_json(&json!({ "b": 1, "a": { "d": [{ "z": 1, "y": 2 }], "c": 3 } })),
        r#"{"a":{"c":3,"d":[{"y":2,"z":1}]},"b":1}"#
    );
}

#[test]
fn script_tags_escape_their_attributes() {
    let mut attributes = Map::new();
    attributes.insert("data-x".to_owned(), json!("a\"b"));
    assert_eq!(
        render::script_tag("analytics", Some("/a.js?x=1&y=2"), &attributes),
        r#"<script type="text/plain" data-category="analytics" data-x="a&quot;b" data-src="/a.js?x=1&amp;y=2"></script>"#
    );
    assert_eq!(
        render::script_tag("a\"b", None, &Map::new()),
        r#"<script type="text/plain" data-category="a&quot;b">"#
    );
}

#[test]
fn the_preferences_button_guards_its_own_attributes() {
    let attributes: Map<String, Value> = serde_json::from_value(json!({
        "class": "btn <x>",
        "data-cc": "other",
        "type": "submit",
        "onclick": "steal()",
        "data-cc\n": "sneaky",
        "disabled": true,
        "hidden": false,
        "title": null,
    }))
    .unwrap();

    assert_eq!(
        render::preferences_button("Prefs & more", &attributes),
        r#"<button type="button" data-cc="show-preferencesModal" class="btn &lt;x&gt;" disabled>Prefs &amp; more</button>"#
    );
}

#[test]
fn the_preferences_label_falls_back_when_the_translation_is_missing() {
    let (_, translations) = setup(|_| {});
    assert_eq!(render::preferences_label(&translations, "en"), "Manage preferences");

    let (_, translations) = setup(|config| {
        config.translations_override = cookieconsent::OverrideMode::Replace;
        config
            .translation_overrides
            .insert("en".to_owned(), json!({ "cookieconsent": { "consentModal": {} } }));
    });
    assert_eq!(render::preferences_label(&translations, "en"), "Manage preferences");
}

#[test]
fn iframe_placeholders_carry_their_options() {
    let options = IframeOptions {
        params: Some("start=10&mute=1".to_owned()),
        thumbnail: None,
        ratio: Some("16:9".to_owned()),
        autoscale: true,
    };
    assert_eq!(
        render::iframe_tag("youtube", "abc", &options),
        r#"<div data-service="youtube" data-id="abc" data-params="start=10&amp;mute=1" data-ratio="16:9" data-autoscale></div>"#
    );
}

fn app_with_views() -> ApplicationBuilder {
    common::configure().with_views(|views, _| {
        views.namespace("test", "tests/views");
    })
}

fn route(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder.with_routing(|routing, _| {
        routing.web(|route| {
            route.get("/page", async || view("test::page", ()));
            route.get("/page-de", async || {
                cookieconsent::use_locale("de");
                view("test::page", ())
            });
            route.get("/tags", async || view("test::tags", ()));
        });
    })
}

#[laravel::test]
async fn the_scripts_load_the_assets_config_and_log_script() {
    let body = route(app_with_views()).create().get("/page").await.assert_ok().text();

    assert!(
        body.contains(r#"<link rel="stylesheet" href="http://localhost/vendor/cookieconsent/cookieconsent.css?id="#),
        "{body}"
    );
    assert!(
        body.contains(r#"<script src="http://localhost/vendor/cookieconsent/cookieconsent.umd.js?id="#),
        "{body}"
    );
    assert!(body.contains("let config = (function revive(node) {"), "{body}");
    assert!(body.contains("window.CookieConsent.run(config)"), "{body}");
    assert!(body.contains("cookie-consent/log"), "{body}");
    assert!(body.contains("headers['X-CSRF-TOKEN'] = csrfToken;"), "{body}");
    assert!(body.contains("_token: csrfToken"), "{body}");
    assert!(!body.contains("__CSRF"), "{body}");
    assert!(
        body.contains(r#"<button type="button" data-cc="show-preferencesModal">Manage preferences</button>"#),
        "{body}"
    );
}

#[laravel::test]
async fn a_shared_locale_selects_the_banner_language() {
    let body = route(app_with_views())
        .create()
        .get("/page-de")
        .await
        .assert_ok()
        .text();
    assert!(body.contains(r"\u0022default\u0022:\u0022de\u0022"), "{body}");
}

#[laravel::test]
async fn without_csrf_or_logging_the_script_omits_them() {
    let body = route(app_with_views().with_config(|config, _| {
        config.section_mut::<CookieConsentConfig>().logging.csrf = false;
    }))
    .create()
    .get("/page")
    .await
    .text();
    assert!(body.contains("cookie-consent/log"), "{body}");
    assert!(!body.contains("X-CSRF-TOKEN"), "{body}");
    assert!(!body.contains("_token"), "{body}");

    let body = route(app_with_views().with_config(|config, _| {
        config.section_mut::<CookieConsentConfig>().logging.enabled = false;
    }))
    .create()
    .get("/page")
    .await
    .text();
    assert!(!body.contains("cookie-consent/log"), "{body}");
    assert!(body.contains("window.CookieConsent.run(config)"), "{body}");
}

#[laravel::test]
async fn deferred_assets_load_without_blocking() {
    let body = route(app_with_views().with_config(|config, _| {
        config.section_mut::<CookieConsentConfig>().defer_assets = true;
    }))
    .create()
    .get("/page")
    .await
    .text();

    assert!(
        body.contains(r#"media="print" id="cookieconsent-stylesheet""#),
        "{body}"
    );
    assert!(
        body.contains(r#"defer src="http://localhost/vendor/cookieconsent/cookieconsent.umd.js?id="#),
        "{body}"
    );
    assert!(body.contains("window._ccDeferred = { flush: flush"), "{body}");
    assert!(body.contains("deferred.hideUntilStyled();"), "{body}");
}

#[laravel::test]
async fn translated_text_cannot_break_out_of_the_script() {
    let body = route(app_with_views().with_config(|config, _| {
        config
            .section_mut::<CookieConsentConfig>()
            .translation_overrides
            .insert(
                "en".to_owned(),
                json!({ "cookieconsent": { "consentModal": { "title": "</script><script>alert(1)</script>" } } }),
            );
    }))
    .create()
    .get("/page")
    .await
    .text();

    assert!(!body.contains("</script><script>alert(1)"), "{body}");
}

#[laravel::test]
async fn template_functions_render_tags_and_iframemanager() {
    let body = route(app_with_views().with_config(|config, _| {
        let section = config.section_mut::<CookieConsentConfig>();
        section.iframemanager.enabled = true;
        section.iframemanager.services = json!({
            "youtube": { "category": "marketing", "embedUrl": "https://www.youtube-nocookie.com/embed/{data-id}" }
        });
    }))
    .create()
    .get("/tags")
    .await
    .assert_ok()
    .text();

    assert!(body.contains(r#"<script type="text/plain" data-category="analytics" data-src="https://example.com/a.js?x=1&amp;y=2"></script>"#), "{body}");
    assert!(
        body.contains(
            r#"<script type="text/plain" data-category="marketing" data-service="ads">console.log("hi");</script>"#
        ),
        "{body}"
    );
    assert!(
        body.contains(r#"<button type="button" data-cc="show-preferencesModal" class="btn" disabled>Change</button>"#),
        "{body}"
    );
    assert!(
        body.contains(r#"<div data-service="youtube" data-id="abc&quot;def" data-ratio="16:9" data-autoscale></div>"#),
        "{body}"
    );
    assert!(body.contains("/vendor/cookieconsent/iframemanager.js?id="), "{body}");
    assert!(body.contains("im.run(imConfig);"), "{body}");
    assert!(body.contains("marketing"), "{body}");
    assert!(body.contains("loadBtn"), "{body}");
}

#[laravel::test]
async fn iframemanager_renders_nothing_when_disabled() {
    let body = route(app_with_views()).create().get("/tags").await.assert_ok().text();
    assert!(!body.contains("iframemanager.js"), "{body}");
}

#[test]
fn request_context_defaults_to_nothing() {
    let context = RequestContext::default();
    assert!(context.csrf_token.is_none() && context.nonce.is_none());
}
