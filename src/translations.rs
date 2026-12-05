use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::config::{CookieConsentConfig, OverrideMode};

macro_rules! bundled {
    ($($locale:literal),* $(,)?) => {
        &[$((
            $locale,
            include_str!(concat!("../resources/lang/", $locale, "/cookieconsent.json")),
            include_str!(concat!("../resources/lang/", $locale, "/iframemanager.json")),
        )),*]
    };
}

/// Every locale the package ships: (locale, cookieconsent JSON, iframemanager JSON).
const BUNDLED: &[(&str, &str, &str)] = bundled![
    "bg", "cs", "de", "el", "en", "es", "et", "fi", "fr", "hr", "hu", "it", "lt", "lv", "nl", "pl", "pt", "sk", "sl",
    "sq", "sv", "uk",
];

/// The locales the package ships translations for.
pub fn bundled_locales() -> impl Iterator<Item = &'static str> {
    BUNDLED.iter().map(|(locale, _, _)| *locale)
}

/// Which strings a translation belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The banner and preferences modal.
    CookieConsent,
    /// iframemanager's click-to-load notices, keyed by service.
    IframeManager,
}

impl Group {
    const fn key(self) -> &'static str {
        match self {
            Self::CookieConsent => "cookieconsent",
            Self::IframeManager => "iframemanager",
        }
    }
}

/// The bundled translations with the application's overrides applied. Resolve it from the
/// container: `Inject<Translations>`.
#[derive(Debug, Clone)]
pub struct Translations {
    locales: BTreeMap<String, Map<String, Value>>,
    fallback_locale: String,
}

impl Translations {
    pub fn new(config: &CookieConsentConfig) -> Self {
        let mut locales: BTreeMap<String, Map<String, Value>> = BUNDLED
            .iter()
            .map(|(locale, cookieconsent, iframemanager)| {
                let mut groups = Map::new();
                groups.insert(Group::CookieConsent.key().to_owned(), parse(locale, cookieconsent));
                groups.insert(Group::IframeManager.key().to_owned(), parse(locale, iframemanager));
                ((*locale).to_owned(), groups)
            })
            .collect();

        for (locale, groups) in &config.translation_overrides {
            let Some(groups) = groups.as_object() else { continue };
            let target = locales.entry(locale.clone()).or_default();
            for (group, lines) in groups {
                match (config.translations_override, target.get_mut(group)) {
                    (OverrideMode::Merge, Some(existing)) => merge(existing, lines),
                    _ => {
                        target.insert(group.clone(), lines.clone());
                    }
                }
            }
        }

        Self {
            locales,
            fallback_locale: config.fallback_locale.clone(),
        }
    }

    /// The lines for `locale`, trying the exact locale (`pt-BR`), then its language (`pt`),
    /// then the fallback locale. Returns the locale that matched with its lines.
    pub fn get(&self, group: Group, locale: &str) -> Option<(&str, &Value)> {
        let language = locale.split(['-', '_']).next().unwrap_or(locale);

        [locale, language, self.fallback_locale.as_str()]
            .into_iter()
            .find_map(|candidate| {
                let (matched, groups) = self.locales.get_key_value(candidate)?;
                Some((matched.as_str(), groups.get(group.key())?))
            })
    }

    /// Every locale with lines for `group`, bundled or added by an override.
    pub fn locales(&self, group: Group) -> impl Iterator<Item = (&str, &Value)> {
        self.locales
            .iter()
            .filter_map(move |(locale, groups)| Some((locale.as_str(), groups.get(group.key())?)))
    }
}

fn parse(locale: &str, json: &str) -> Value {
    serde_json::from_str(json)
        .unwrap_or_else(|error| panic!("the bundled `{locale}` translation is invalid JSON: {error}"))
}

/// Objects merge key by key; anything else, lists included, replaces the existing value.
pub(crate) fn merge(existing: &mut Value, overrides: &Value) {
    match (existing, overrides) {
        (Value::Object(existing), Value::Object(overrides)) => {
            for (key, value) in overrides {
                match existing.get_mut(key) {
                    Some(current) => merge(current, value),
                    None => {
                        existing.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (existing, overrides) => *existing = overrides.clone(),
    }
}
