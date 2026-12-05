//! MiniJinja functions, the Rust counterparts of the PHP package's Blade directives:
//!
//! | Blade | MiniJinja |
//! | --- | --- |
//! | `@cookieconsent` | `{{ cookieconsent_scripts() }}` |
//! | `@cookiescript('analytics', 'https://..')` | `{{ cookiescript("analytics", "https://..") }}` |
//! | `@cookiescript('analytics') .. @endcookiescript` | `{% filter cookiescript("analytics") %}..{% endfilter %}` |
//! | `@cookiepreferences` | `{{ cookie_preferences() }}` |
//! | `@iframemanager` | `{{ cookieconsent_iframemanager() }}` |
//! | `@iframe('youtube', $id)` | `{{ iframe("youtube", id) }}` |
//! | `@consent('analytics') .. @endconsent` | `{% if consent("analytics") %}..{% endif %}` |

use std::sync::Arc;

use laravel::view::ViewConfig;
use laravel::view::minijinja::{Environment, Error, ErrorKind, State, Value};
use serde_json::Map;

use crate::config::CookieConsentConfig;
use crate::consent::CATEGORIES_KEY;
use crate::render::{self, IframeOptions, LOCALE_KEY, RequestContext};
use crate::translations::Translations;

pub(crate) fn register(views: &mut ViewConfig, config: Arc<CookieConsentConfig>, translations: Arc<Translations>) {
    views.minijinja(move |environment| add(environment, &config, &translations));
}

fn add(environment: &mut Environment<'static>, config: &Arc<CookieConsentConfig>, translations: &Arc<Translations>) {
    let (c, t) = (config.clone(), translations.clone());
    environment.add_function("cookieconsent_scripts", move |state: &State, locale: Option<String>| {
        let locale = request_locale(state, locale, &c);
        render::scripts(&c, &t, &locale, &RequestContext::current())
            .map(Value::from_safe_string)
            .map_err(failed)
    });

    let (c, t) = (config.clone(), translations.clone());
    environment.add_function(
        "cookieconsent_iframemanager",
        move |state: &State, locale: Option<String>| {
            let locale = request_locale(state, locale, &c);
            render::iframemanager(&c, &t, &locale, &RequestContext::current())
                .map(Value::from_safe_string)
                .map_err(failed)
        },
    );

    let (c, t) = (config.clone(), translations.clone());
    environment.add_function(
        "cookie_preferences",
        move |state: &State, label: Option<String>, attributes: Option<Value>| -> Result<Value, Error> {
            let label = label.unwrap_or_else(|| render::preferences_label(&t, &request_locale(state, None, &c)));
            Ok(Value::from_safe_string(render::preferences_button(
                &label,
                &map(attributes)?,
            )))
        },
    );

    environment.add_function(
        "cookiescript",
        |category: &str, src: &str, attributes: Option<Value>| -> Result<Value, Error> {
            Ok(Value::from_safe_string(render::script_tag(
                category,
                Some(src),
                &map(attributes)?,
            )))
        },
    );
    environment.add_filter(
        "cookiescript",
        |body: &str, category: &str, attributes: Option<Value>| -> Result<Value, Error> {
            let open = render::script_tag(category, None, &map(attributes)?);
            Ok(Value::from_safe_string(format!("{open}{body}</script>")))
        },
    );

    environment.add_function("consent", |state: &State, category: &str| {
        state
            .lookup(CATEGORIES_KEY)
            .and_then(|categories| {
                categories
                    .try_iter()
                    .ok()
                    .map(|mut it| it.any(|c| c.as_str() == Some(category)))
            })
            .unwrap_or(false)
    });

    environment.add_function(
        "iframe",
        |service: &str, id: &str, options: Option<Value>| -> Result<Value, Error> {
            let options = map(options)?;
            let text = |name: &str| options.get(name).and_then(|value| value.as_str().map(str::to_owned));
            let options = IframeOptions {
                params: text("params"),
                thumbnail: text("thumbnail"),
                ratio: text("ratio"),
                autoscale: options
                    .get("autoscale")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            };
            Ok(Value::from_safe_string(render::iframe_tag(service, id, &options)))
        },
    );
}

/// An explicit locale argument, else the one shared with [`render::use_locale`], else the
/// fallback locale.
fn request_locale(state: &State, locale: Option<String>, config: &CookieConsentConfig) -> String {
    locale
        .or_else(|| {
            state
                .lookup(LOCALE_KEY)
                .and_then(|value| value.as_str().map(str::to_owned))
        })
        .unwrap_or_else(|| config.fallback_locale.clone())
}

fn map(value: Option<Value>) -> Result<Map<String, serde_json::Value>, Error> {
    match value {
        None => Ok(Map::new()),
        Some(value) if value.is_none() || value.is_undefined() => Ok(Map::new()),
        Some(value) => match serde_json::to_value(&value) {
            Ok(serde_json::Value::Object(map)) => Ok(map),
            _ => Err(Error::new(ErrorKind::InvalidOperation, "expected a map of attributes")),
        },
    }
}

#[allow(clippy::needless_pass_by_value)]
fn failed(error: laravel::Error) -> Error {
    Error::new(ErrorKind::InvalidOperation, error.to_string())
}
