//! Reading the visitor's consent on the server.
//!
//! The banner script stores consent in a plaintext cookie. `EncryptCookies` drops cookies it
//! can't decrypt, so a global middleware ([`CaptureConsentCookie`]) reads the raw cookie before
//! `EncryptCookies` runs and keeps it as a request extension. This works whether or not the
//! application also excludes the cookie from encryption.

use laravel::http::{Middleware, Next, Request, Response};
use serde_json::Value;

use crate::config::CookieConsentConfig;

/// The view-share key holding the accepted categories for the [`consent`] template function.
pub const CATEGORIES_KEY: &str = "cookieconsent_categories";

/// The visitor's consent, as the banner stored it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Consent {
    cookie: Option<Value>,
}

impl Consent {
    /// The consent of the current request. Empty when the visitor hasn't decided, or when the
    /// provider isn't registered.
    pub fn of(request: &Request) -> Self {
        request.extension::<Self>().cloned().unwrap_or_default()
    }

    /// Parse the cookie's value: JSON, or URL-encoded JSON as the banner writes it.
    pub fn from_cookie(value: &str) -> Self {
        let parsed = serde_json::from_str::<Value>(value)
            .ok()
            .or_else(|| serde_json::from_str::<Value>(&percent_decode(value)).ok())
            .filter(Value::is_object);
        Self { cookie: parsed }
    }

    /// The whole cookie object, if the visitor has decided.
    pub const fn cookie(&self) -> Option<&Value> {
        self.cookie.as_ref()
    }

    /// The accepted categories.
    pub fn categories(&self) -> Vec<String> {
        self.cookie
            .as_ref()
            .and_then(|cookie| cookie.get("categories")?.as_array())
            .map(|categories| {
                categories
                    .iter()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether the visitor accepted `category`.
    pub fn has(&self, category: &str) -> bool {
        self.categories().iter().any(|accepted| accepted == category)
    }

    /// `"all"`, `"necessary"` or `"custom"` against the configured categories, or `None` before
    /// the visitor decides.
    pub fn accept_type(&self, config: &CookieConsentConfig) -> Option<&'static str> {
        self.cookie.as_ref()?;
        let accepted = self.categories();
        let configured = config.options.get("categories").and_then(Value::as_object);
        let configured: Vec<(&String, &Value)> = configured.into_iter().flatten().collect();

        if configured.iter().all(|(name, _)| accepted.contains(name)) {
            return Some("all");
        }
        let read_only = |name: &String| {
            configured.iter().any(|(configured, category)| {
                *configured == name && category.get("readOnly") == Some(&Value::Bool(true))
            })
        };
        if accepted.iter().all(read_only) {
            return Some("necessary");
        }
        Some("custom")
    }
}

/// Keeps the raw consent cookie as a [`Consent`] request extension. A global middleware, so it
/// runs before `EncryptCookies` drops the plaintext cookie.
#[derive(Debug, Clone)]
pub struct CaptureConsentCookie {
    cookie_name: String,
}

impl CaptureConsentCookie {
    pub fn new(cookie_name: impl Into<String>) -> Self {
        Self {
            cookie_name: cookie_name.into(),
        }
    }
}

impl Middleware for CaptureConsentCookie {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let consent = request
            .header("cookie")
            .and_then(|header| {
                header
                    .split(';')
                    .filter_map(|pair| pair.trim().split_once('='))
                    .find(|(name, _)| *name == self.cookie_name)
                    .map(|(_, value)| value.trim().to_owned())
            })
            .filter(|value| !value.is_empty())
            .map(|value| Consent::from_cookie(&value));

        if let Some(consent) = consent {
            request.extensions_mut().insert(consent);
        }
        Ok(next.run(request).await)
    }
}

/// Shares the accepted categories with every view of the request, for the `consent()`
/// template function.
#[derive(Debug, Clone, Copy)]
pub struct ShareConsent;

impl Middleware for ShareConsent {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        laravel::view::share(CATEGORIES_KEY, Consent::of(&request).categories());
        Ok(next.run(request).await)
    }
}

/// Responds `403` unless the visitor accepted a category. PHP's `consent:analytics` route
/// middleware:
///
/// ```ignore
/// route.get("/stats", stats::index).middleware(RequireConsent::category("analytics"));
/// ```
#[derive(Debug, Clone)]
pub struct RequireConsent {
    category: String,
}

impl RequireConsent {
    pub fn category(category: impl Into<String>) -> Self {
        Self {
            category: category.into(),
        }
    }
}

impl Middleware for RequireConsent {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if !Consent::of(&request).has(&self.category) {
            return Err(laravel::abort_with(
                403,
                format!("Consent for [{}] has not been given.", self.category),
            ));
        }
        Ok(next.run(request).await)
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| value.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
