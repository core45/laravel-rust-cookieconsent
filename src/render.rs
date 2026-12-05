//! The HTML and JavaScript the banner needs, ported from the PHP package's `ConfigBuilder`,
//! `ScriptsRenderer`, `ScriptTag`, `PreferencesButton`, `IframeTag` and `IframemanagerRenderer`.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::config::{CookieConsentConfig, TranslationsMode};
use crate::translations::{Group, Translations, merge};

/// The URL path the banner posts consent decisions to.
pub const LOG_PATH: &str = "cookie-consent/log";

/// The view-share key that selects the banner's locale for the current request. Set it from a
/// middleware with [`use_locale`].
pub const LOCALE_KEY: &str = "cookieconsent_locale";

/// Render the banner in `locale` for every view of the current request. Call it from a
/// middleware that knows the visitor's language; without it the banner uses
/// `fallback_locale`.
pub fn use_locale(locale: &str) {
    laravel::view::share(LOCALE_KEY, locale);
}

/// A cookie-matching pattern for `options`, such as `autoClear.cookies[].name`. The inline
/// script turns it into a JavaScript `RegExp`.
pub fn regex(pattern: &str, flags: &str) -> Value {
    json!({ "__regex__": pattern, "flags": flags })
}

/// The object passed to `CookieConsent.run()` for `locale`.
pub fn run_config(config: &CookieConsentConfig, translations: &Translations, locale: &str) -> Value {
    let mut run = config.options.as_object().cloned().unwrap_or_default();
    run.insert(
        "cookie".to_owned(),
        serde_json::to_value(&config.cookie).unwrap_or(Value::Null),
    );

    let locale = resolved_locale(config, translations, locale);
    let mut lines = Map::new();
    match config.translations {
        TranslationsMode::Active => {
            if let Some((_, value)) = translations.get(Group::CookieConsent, &locale) {
                lines.insert(locale.clone(), value.clone());
            }
        }
        TranslationsMode::All => {
            for (code, value) in translations.locales(Group::CookieConsent) {
                lines.insert(code.to_owned(), value.clone());
            }
        }
    }

    let mut language = json!({ "default": locale, "translations": lines });
    if let Some(custom) = run.remove("language") {
        merge(&mut language, &custom);
    }

    let categories: Vec<String> = run
        .get("categories")
        .and_then(Value::as_object)
        .map(|categories| categories.keys().cloned().collect())
        .unwrap_or_default();
    if let Some(translations) = language.get_mut("translations").and_then(Value::as_object_mut) {
        for lines in translations.values_mut() {
            drop_orphan_sections(lines, &categories);
        }
    }

    run.insert("language".to_owned(), language);
    Value::Object(run)
}

/// SHA-256 of the canonical `run()` config plus `logging.policy_version`: what the visitor saw
/// when they decided. Stored with every consent log row.
pub fn policy_hash(config: &CookieConsentConfig, translations: &Translations, locale: &str) -> String {
    let mut payload = canonical_json(&run_config(config, translations, locale));
    payload.push_str(config.logging.policy_version.as_deref().unwrap_or_default());
    hex::encode(Sha256::digest(payload.as_bytes()))
}

/// JSON with object keys sorted at every level, so equal configs hash equally.
pub fn canonical_json(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by_key(|(key, _)| *key);
                let mut out = Map::new();
                for (key, value) in entries {
                    out.insert(key.clone(), sorted(value));
                }
                Value::Object(out)
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }

    // A map that preserves insertion order keeps the sorted order; a sorted map sorts anyway.
    serde_json::to_string(&sorted(value)).unwrap_or_default()
}

/// The locale that has translations: `locale`, its language, or `fallback_locale`.
pub fn resolved_locale(config: &CookieConsentConfig, translations: &Translations, locale: &str) -> String {
    translations
        .get(Group::CookieConsent, locale)
        .map_or_else(|| config.fallback_locale.clone(), |(matched, _)| matched.to_owned())
}

/// Remove `preferencesModal.sections` whose `linkedCategory` isn't a configured category.
fn drop_orphan_sections(lines: &mut Value, categories: &[String]) {
    let Some(sections) = lines
        .pointer_mut("/preferencesModal/sections")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    sections.retain(|section| match section.get("linkedCategory") {
        None => true,
        Some(Value::String(category)) => categories.contains(category),
        Some(Value::Number(category)) => categories.contains(&category.to_string()),
        Some(_) => false,
    });
}

/// What the scripts need from the current request.
#[derive(Debug, Clone, Default)]
pub struct RequestContext {
    pub csrf_token: Option<String>,
    pub nonce: Option<String>,
}

impl RequestContext {
    /// The CSRF token and CSP nonce of the current request, when it has them.
    pub fn current() -> Self {
        Self {
            csrf_token: laravel::session::csrf_token().ok(),
            nonce: laravel::view::csp_nonce(),
        }
    }
}

/// The stylesheet, library, inline config and start-up script for the banner. Place it in
/// `<head>`.
pub fn scripts(
    config: &CookieConsentConfig,
    translations: &Translations,
    locale: &str,
    request: &RequestContext,
) -> laravel::Result<String> {
    let nonce = nonce_attribute(request);
    let run = laravel::view::js(run_config(config, translations, locale))?.into_string();
    let logging = config.logging.enabled;
    let csrf_token = request.csrf_token.as_deref().filter(|_| logging && config.logging.csrf);

    let mut html = String::new();
    if config.defer_assets {
        html.push_str(&deferred_assets(&nonce));
    } else {
        let _ = writeln!(
            html,
            r#"<link rel="stylesheet" href="{}">"#,
            escape(&laravel::url::vendor_asset("cookieconsent", "cookieconsent.css"))
        );
        let _ = writeln!(
            html,
            r#"<script{nonce} src="{}"></script>"#,
            escape(&laravel::url::vendor_asset("cookieconsent", "cookieconsent.umd.js"))
        );
    }

    let _ = writeln!(
        html,
        "<script{nonce}>\nlet config = (function revive(node) {{{REVIVE}}})({run});"
    );
    if logging {
        let log_url = laravel::view::js(laravel::url::to(LOG_PATH))?.into_string();
        let token = laravel::view::js(csrf_token)?.into_string();
        let header = if csrf_token.is_some() {
            "headers['X-CSRF-TOKEN'] = csrfToken;"
        } else {
            ""
        };
        let body_token = if csrf_token.is_some() { "_token: csrfToken" } else { "" };
        html.push_str(
            &LOG_SCRIPT
                .replace("__LOG_URL__", &log_url)
                .replace("__CSRF_TOKEN__", &token)
                .replace("__CSRF_HEADER__", header)
                .replace("__CSRF_BODY__", body_token),
        );
    }
    html.push_str("</script>\n");

    let start = if config.defer_assets { START_DEFERRED } else { START };
    let _ = writeln!(html, "<script{nonce}>\n{start}</script>");
    Ok(html)
}

/// iframemanager's stylesheet, library and config, or nothing when it's disabled. Place it
/// after [`scripts`].
pub fn iframemanager(
    config: &CookieConsentConfig,
    translations: &Translations,
    locale: &str,
    request: &RequestContext,
) -> laravel::Result<String> {
    if !config.iframemanager.enabled {
        return Ok(String::new());
    }

    let locale = resolved_locale(config, translations, locale);
    let lines = translations.get(Group::IframeManager, &locale).map(|(_, lines)| lines);
    let mut services = Map::new();
    let mut category_map = Map::new();
    for (name, service) in config.iframemanager.services.as_object().into_iter().flatten() {
        let mut service = service.as_object().cloned().unwrap_or_default();
        let category = service
            .remove("category")
            .and_then(|category| category.as_str().map(str::to_owned))
            .unwrap_or_else(|| "necessary".to_owned());
        category_map.insert(name.clone(), Value::String(category));

        if let Some(service_lines) = lines.and_then(|lines| lines.get(name)) {
            let mut languages = Map::new();
            languages.insert(locale.clone(), service_lines.clone());
            if let Some(Value::Object(custom)) = service.remove("languages") {
                languages.extend(custom);
            }
            service.insert("languages".to_owned(), Value::Object(languages));
        }
        services.insert(name.clone(), Value::Object(service));
    }

    let nonce = nonce_attribute(request);
    let im_config = laravel::view::js(json!({ "currLang": locale, "services": services }))?.into_string();
    let category_map = laravel::view::js(Value::Object(category_map))?.into_string();

    let mut html = String::new();
    let _ = writeln!(
        html,
        r#"<link rel="stylesheet" href="{}">"#,
        escape(&laravel::url::vendor_asset("cookieconsent", "iframemanager.css"))
    );
    let _ = writeln!(
        html,
        r#"<script{nonce} src="{}"></script>"#,
        escape(&laravel::url::vendor_asset("cookieconsent", "iframemanager.js"))
    );
    let _ = writeln!(html, "<script{nonce}>\nlet imConfig = {im_config};\n</script>");
    let _ = writeln!(
        html,
        "<script{nonce}>\n{}</script>",
        IFRAMEMANAGER_START.replace("__CATEGORY_MAP__", &category_map)
    );
    Ok(html)
}

/// A `<script type="text/plain">` that the banner activates once `category` is accepted. With
/// `src`, the whole tag (the library loads `data-src`); without, only the opening tag for an
/// inline script the caller closes.
pub fn script_tag(category: &str, src: Option<&str>, attributes: &Map<String, Value>) -> String {
    let mut html = format!(r#"<script type="text/plain" data-category="{}""#, escape(category));
    for (name, value) in attributes {
        let _ = write!(html, r#" {}="{}""#, escape(name), escape(&attribute_text(value)));
    }
    match src {
        Some(src) => {
            let _ = write!(html, r#" data-src="{}"></script>"#, escape(src));
        }
        None => html.push('>'),
    }
    html
}

/// A button that opens the preferences modal. `data-cc`, `type` and `on*` attributes are
/// ignored, as are names that aren't valid attribute names. `true` renders a bare attribute;
/// `false` and `null` drop it.
pub fn preferences_button(label: &str, attributes: &Map<String, Value>) -> String {
    let mut html = r#"<button type="button" data-cc="show-preferencesModal""#.to_owned();
    for (name, value) in attributes {
        let name = name.to_lowercase();
        if ["data-cc", "type"].contains(&name.as_str()) || name.starts_with("on") || !is_attribute_name(&name) {
            continue;
        }
        match value {
            Value::Bool(false) | Value::Null => {}
            Value::Bool(true) => {
                let _ = write!(html, " {name}");
            }
            value => {
                let _ = write!(html, r#" {name}="{}""#, escape(&attribute_text(value)));
            }
        }
    }
    let _ = write!(html, ">{}</button>", escape(label));
    html
}

/// The label for [`preferences_button`] in `locale`: the translation of
/// `consentModal.showPreferencesBtn`, or "Manage preferences" for sites that removed it.
pub fn preferences_label(translations: &Translations, locale: &str) -> String {
    translations
        .get(Group::CookieConsent, locale)
        .and_then(|(_, lines)| {
            lines
                .pointer("/consentModal/showPreferencesBtn")?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Manage preferences".to_owned())
}

/// Options for [`iframe_tag`].
#[derive(Debug, Clone, Default)]
pub struct IframeOptions {
    pub params: Option<String>,
    pub thumbnail: Option<String>,
    pub ratio: Option<String>,
    pub autoscale: bool,
}

/// A placeholder that iframemanager turns into the embed once its service is accepted.
pub fn iframe_tag(service: &str, id: &str, options: &IframeOptions) -> String {
    let mut html = format!(r#"<div data-service="{}" data-id="{}""#, escape(service), escape(id));
    for (name, value) in [
        ("params", &options.params),
        ("thumbnail", &options.thumbnail),
        ("ratio", &options.ratio),
    ] {
        if let Some(value) = value {
            let _ = write!(html, r#" data-{name}="{}""#, escape(value));
        }
    }
    if options.autoscale {
        html.push_str(" data-autoscale");
    }
    html.push_str("></div>");
    html
}

fn is_attribute_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first == '_' || first == ':')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ':' | '.' | '-'))
}

fn attribute_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn nonce_attribute(request: &RequestContext) -> String {
    request
        .nonce
        .as_deref()
        .map(|nonce| format!(r#" nonce="{}""#, escape(nonce)))
        .unwrap_or_default()
}

/// HTML-escape text for element content and quoted attributes, as PHP's `e()` does.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            c => out.push(c),
        }
    }
    out
}

fn deferred_assets(nonce: &str) -> String {
    format!(
        "<link rel=\"stylesheet\" href=\"{css}\" media=\"print\" id=\"cookieconsent-stylesheet\">\n<script{nonce}>\n{DEFERRED_STUB}</script>\n<script{nonce} defer src=\"{js}\" id=\"cookieconsent-library\"></script>\n",
        css = escape(&laravel::url::vendor_asset("cookieconsent", "cookieconsent.css")),
        js = escape(&laravel::url::vendor_asset("cookieconsent", "cookieconsent.umd.js")),
    )
}

const REVIVE: &str = include_str!("../resources/js/revive.js");
const LOG_SCRIPT: &str = include_str!("../resources/js/log.js");
const START: &str = include_str!("../resources/js/start.js");
const START_DEFERRED: &str = include_str!("../resources/js/start-deferred.js");
const DEFERRED_STUB: &str = include_str!("../resources/js/deferred-stub.js");
const IFRAMEMANAGER_START: &str = include_str!("../resources/js/iframemanager-start.js");
