mod common;

use cookieconsent::{CookieConsentConfig, Group, OverrideMode, Translations, bundled_locales};
use laravel::container::Inject;
use laravel::testing::prelude::*;
use serde_json::json;

fn build(change: impl FnOnce(&mut CookieConsentConfig)) -> Translations {
    let mut config = CookieConsentConfig::default();
    change(&mut config);
    Translations::new(&config)
}

#[test]
fn every_locale_directory_is_bundled() {
    let mut on_disk: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/lang"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    on_disk.sort();

    assert_eq!(on_disk, bundled_locales().collect::<Vec<_>>());
    assert_eq!(on_disk.len(), 22);
}

#[test]
fn every_bundled_locale_has_both_groups_and_the_same_shape_as_english() {
    let translations = build(|_| {});
    let (_, english) = translations.get(Group::CookieConsent, "en").unwrap();
    let english_sections = english["preferencesModal"]["sections"].as_array().unwrap().len();

    for locale in bundled_locales() {
        let (matched, lines) = translations.get(Group::CookieConsent, locale).unwrap();
        assert_eq!(matched, locale);
        assert!(lines["consentModal"]["title"].is_string(), "{locale}");
        assert_eq!(
            lines["preferencesModal"]["sections"].as_array().map(Vec::len),
            Some(english_sections),
            "{locale}"
        );
        assert!(translations.get(Group::IframeManager, locale).unwrap().1["youtube"]["loadBtn"].is_string());
    }
}

#[test]
fn non_ascii_text_survives_the_conversion() {
    let translations = build(|_| {});
    let title = translations.get(Group::CookieConsent, "bg").unwrap().1["consentModal"]["title"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(title.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)), "{title}");
}

#[test]
fn locales_fall_back_to_their_language_then_the_fallback_locale() {
    let translations = build(|_| {});
    assert_eq!(translations.get(Group::CookieConsent, "pt-BR").unwrap().0, "pt");
    assert_eq!(translations.get(Group::CookieConsent, "de_AT").unwrap().0, "de");
    assert_eq!(translations.get(Group::CookieConsent, "ja").unwrap().0, "en");

    let german_fallback = build(|config| config.fallback_locale = "de".to_owned());
    assert_eq!(german_fallback.get(Group::CookieConsent, "ja").unwrap().0, "de");
}

#[test]
fn merge_overrides_change_single_lines_and_replace_lists() {
    let translations = build(|config| {
        config.translation_overrides.insert(
            "en".to_owned(),
            json!({ "cookieconsent": {
                "consentModal": { "title": "Cookies here" },
                "preferencesModal": { "sections": [{ "title": "Only one" }] },
            }}),
        );
    });
    let (_, lines) = translations.get(Group::CookieConsent, "en").unwrap();

    assert_eq!(lines["consentModal"]["title"], "Cookies here");
    assert_eq!(lines["consentModal"]["acceptAllBtn"], "Accept all");
    assert_eq!(lines["preferencesModal"]["sections"], json!([{ "title": "Only one" }]));
    assert_eq!(lines["preferencesModal"]["title"], "Cookie preferences");
}

#[test]
fn replace_overrides_swap_the_whole_group() {
    let translations = build(|config| {
        config.translations_override = OverrideMode::Replace;
        config.translation_overrides.insert(
            "en".to_owned(),
            json!({ "cookieconsent": { "consentModal": { "title": "Only this" } } }),
        );
    });
    let (_, lines) = translations.get(Group::CookieConsent, "en").unwrap();

    assert_eq!(lines, &json!({ "consentModal": { "title": "Only this" } }));
    assert!(translations.get(Group::IframeManager, "en").unwrap().1["youtube"].is_object());
}

#[test]
fn an_override_can_add_a_locale() {
    let translations = build(|config| {
        config.translation_overrides.insert(
            "ja".to_owned(),
            json!({ "cookieconsent": { "consentModal": { "title": "クッキー" } } }),
        );
    });

    assert_eq!(translations.get(Group::CookieConsent, "ja").unwrap().0, "ja");
    assert_eq!(translations.get(Group::IframeManager, "ja").unwrap().0, "en");
    assert_eq!(translations.locales(Group::CookieConsent).count(), 23);
}

#[laravel::test]
async fn the_container_serves_translations_with_app_overrides() {
    let app = common::configure()
        .with_config(|config, _| {
            config
                .section_mut::<CookieConsentConfig>()
                .translation_overrides
                .insert(
                    "en".to_owned(),
                    json!({ "cookieconsent": { "consentModal": { "title": "From the app" } } }),
                );
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/title", async |translations: Inject<Translations>| {
                    translations.get(Group::CookieConsent, "en").unwrap().1["consentModal"]["title"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                });
            });
        })
        .create();

    app.get("/title").await.assert_ok().assert_see("From the app");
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
async fn bad_overrides_and_fallbacks_stop_the_boot() {
    let error = boot_error(|config| {
        config.translation_overrides.insert("en".to_owned(), json!("nope"));
    })
    .await;
    assert!(error.contains("translation_overrides.en"), "{error}");

    let error = boot_error(|config| {
        config
            .translation_overrides
            .insert("en".to_owned(), json!({ "banner": {} }));
    })
    .await;
    assert!(error.contains("isn't a translation group"), "{error}");

    let error = boot_error(|config| config.fallback_locale = "xx".to_owned()).await;
    assert!(error.contains("fallback_locale"), "{error}");
}
