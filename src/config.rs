use std::collections::BTreeMap;

use laravel::config::{Env, Section};
use serde::Serialize;
use serde_json::{Value, json};

/// The package's settings. Override fields in the application's `src/app.rs`:
///
/// ```ignore
/// .with_config(|config, _| {
///     config.section_mut::<cookieconsent::CookieConsentConfig>().defer_assets = true;
/// })
/// ```
#[derive(Debug, Clone, Section)]
pub struct CookieConsentConfig {
    /// The consent cookie. Also sent to `CookieConsent.run()` as its `cookie` option.
    pub cookie: CookieSettings,

    /// Options passed straight to `CookieConsent.run()`, such as `mode`, `revision`,
    /// `guiOptions` and `categories`. Must be a JSON object without a `cookie` key; set
    /// [`cookie`](Self::cookie) instead. See
    /// <https://cookieconsent.orestbida.com/reference/configuration-reference.html>.
    #[section(default = default_options())]
    pub options: Value,

    /// Which locales the banner ships translations for.
    pub translations: TranslationsMode,

    /// The locale to use when a request's locale has no translation.
    #[section(default = "en")]
    pub fallback_locale: String,

    /// Translation overrides by locale, shaped like the bundled files:
    /// `{"de": {"cookieconsent": {"consentModal": {"title": ".."}}, "iframemanager": {..}}}`.
    /// A locale the package doesn't bundle adds a new language.
    pub translation_overrides: BTreeMap<String, Value>,

    /// How overrides combine with the bundled lines.
    pub translations_override: OverrideMode,

    /// Load the script with `defer` and the stylesheet without blocking the first render.
    pub defer_assets: bool,

    /// The consent log.
    #[env(with = LoggingConfig::from_env)]
    pub logging: LoggingConfig,

    /// Click-to-load embeds through iframemanager.
    pub iframemanager: IframeManagerConfig,
}

impl CookieConsentConfig {
    /// Problems that would break the banner or the log at runtime.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();

        if self.cookie.name.trim().is_empty() {
            problems.push("`cookie.name` is empty".to_owned());
        }
        match self.options.as_object() {
            None => problems.push("`options` must be a JSON object".to_owned()),
            Some(options) if options.contains_key("cookie") => {
                problems.push("`options` must not set `cookie`; set `CookieConsentConfig::cookie` instead".to_owned());
            }
            Some(_) => {}
        }
        if self.logging.capture_ip == IpCapture::Hashed
            && self.logging.ip_hash_salt.as_deref().is_none_or(str::is_empty)
        {
            problems.push("`logging.capture_ip` is `Hashed` but `COOKIECONSENT_IP_SALT` isn't set".to_owned());
        }
        if self
            .logging
            .rate_limit
            .is_some_and(|limit| limit.attempts == 0 || limit.per_minutes == 0)
        {
            problems.push("`logging.rate_limit` needs non-zero `attempts` and `per_minutes`".to_owned());
        }
        for (locale, groups) in &self.translation_overrides {
            match groups.as_object() {
                None => problems.push(format!("`translation_overrides.{locale}` must be a JSON object")),
                Some(groups) => {
                    for group in groups
                        .keys()
                        .filter(|group| !["cookieconsent", "iframemanager"].contains(&group.as_str()))
                    {
                        problems.push(format!(
                            "`translation_overrides.{locale}.{group}` isn't a translation group; use `cookieconsent` or `iframemanager`"
                        ));
                    }
                }
            }
        }
        if !crate::translations::bundled_locales().any(|locale| locale == self.fallback_locale)
            && !self.translation_overrides.contains_key(&self.fallback_locale)
        {
            problems.push(format!(
                "`fallback_locale` `{}` has no translations",
                self.fallback_locale
            ));
        }
        if !self.iframemanager.services.is_object() {
            problems.push("`iframemanager.services` must be a JSON object".to_owned());
        }

        problems
    }
}

fn default_options() -> Value {
    json!({
        "mode": "opt-in",
        "revision": 0,
        "guiOptions": {
            "consentModal": { "layout": "box", "position": "bottom left" },
            "preferencesModal": { "layout": "box" },
        },
        "categories": {
            "necessary": { "enabled": true, "readOnly": true },
            "analytics": {
                "autoClear": {
                    "cookies": [{ "name": "_gid" }],
                },
            },
        },
    })
}

/// The consent cookie, as `CookieConsent.run()` expects it.
///
/// The server reads consent from this cookie, so the banner must keep it in a cookie: there is
/// deliberately no `useLocalStorage` option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CookieSettings {
    pub name: String,
    pub expires_after_days: u32,
    /// Defaults to the current host in the browser.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Defaults to `/` in the browser.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Defaults to `Lax` in the browser.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
    /// Defaults to `true` in the browser.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secure: Option<bool>,
}

impl Default for CookieSettings {
    fn default() -> Self {
        Self {
            name: "cc_cookie".to_owned(),
            expires_after_days: 182,
            domain: None,
            path: None,
            same_site: None,
            secure: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TranslationsMode {
    /// Only the request's locale.
    #[default]
    Active,
    /// Every bundled locale, so the banner can switch language without a reload.
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverrideMode {
    /// Override objects merge into the bundled lines key by key. A list replaces the bundled
    /// list whole (PHP merged lists by index, so it couldn't shorten them).
    #[default]
    Merge,
    /// An override group replaces the bundled group for that locale whole.
    Replace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingConfig {
    /// Record each consent decision in `consent_logs`.
    pub enabled: bool,
    /// Require a CSRF token on the log endpoint. When `false`, the route skips
    /// `PreventRequestForgery`.
    pub csrf: bool,
    pub capture_ip: IpCapture,
    /// Salt for `IpCapture::Hashed`, from `COOKIECONSENT_IP_SALT`.
    pub ip_hash_salt: Option<String>,
    pub capture_user_agent: bool,
    /// Store the signed-in user's ID with the decision.
    pub link_user: bool,
    /// The privacy policy version stored with each decision.
    pub policy_version: Option<String>,
    /// Days to keep log rows before `cookieconsent:prune` deletes them. `None` keeps them forever.
    pub retention_days: Option<u32>,
    /// Throttle for the log endpoint. `None` turns rate limiting off.
    pub rate_limit: Option<RateLimit>,
}

impl LoggingConfig {
    /// Always `Some`: `#[env(with = ..)]` falls back to the default on `None`.
    #[allow(clippy::unnecessary_wraps)]
    fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            ip_hash_salt: env.get::<String>("COOKIECONSENT_IP_SALT"),
            ..Self::default()
        })
    }
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            csrf: true,
            capture_ip: IpCapture::Raw,
            ip_hash_salt: None,
            capture_user_agent: true,
            link_user: true,
            policy_version: None,
            retention_days: None,
            rate_limit: Some(RateLimit {
                attempts: 30,
                per_minutes: 1,
            }),
        }
    }
}

/// `attempts` log requests per IP every `per_minutes` minutes. PHP's `'30,1'`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub attempts: u32,
    pub per_minutes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpCapture {
    Raw,
    /// SHA-256 of the IP with `ip_hash_salt`.
    Hashed,
    Off,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IframeManagerConfig {
    pub enabled: bool,
    /// iframemanager's `services` option, keyed by service name.
    pub services: Value,
}

impl Default for IframeManagerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            services: json!({}),
        }
    }
}
