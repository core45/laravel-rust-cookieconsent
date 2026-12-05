//! The consent log: `ConsentLog` model, migration and the log endpoint.

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::pin::Pin;

use laravel::auth::Authenticatable;
use laravel::config::Section;
use laravel::container::{Inject, Registrar};
use laravel::db::Json as DbJson;
use laravel::foundation::ServiceProvider;
use laravel::http::middleware::{LimitBody, PreventRequestForgery, Throttle};
use laravel::model::{Changes, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{CookieConsentConfig, Group, IpCapture, Translations};

/// Largest accepted request body, like PHP's 16 KiB cap.
const MAX_BODY_BYTES: usize = 16_384;

laravel::db::migrations!(fn migrations = "database/migrations");

/// Longest accepted service name, like PHP's `max:64`.
const MAX_SERVICE_NAME_CHARS: usize = 64;

/// The throttle bucket of the log route, so its counts stay apart from equal throttles in the host app.
const THROTTLE_BUCKET: &str = "cookieconsent.log";

type LinkFuture<'a> = Pin<Box<dyn Future<Output = laravel::Result<Option<String>>> + Send + 'a>>;

/// Resolves the signed-in user's ID through the application's real auth guard.
pub(crate) struct UserLinker {
    resolve: Option<for<'a> fn(&'a Request) -> LinkFuture<'a>>,
}

/// Opt-in: stores the signed-in user's ID with each consent log. Add it after
/// [`CookieConsentServiceProvider`](crate::CookieConsentServiceProvider), naming the application's user type:
///
/// ```ignore
/// providers.add(cookieconsent::CookieConsentServiceProvider);
/// providers.add(cookieconsent::LinkUsers::<User>::new());
/// ```
///
/// The user is resolved by the framework's guard (`request.user::<U>()`), so the session guard's user
/// lookup, password fingerprint check and remember cookie all apply. Without this provider, `user_id` is
/// always `NULL`. `logging.link_user = false` turns linking off even with the provider.
pub struct LinkUsers<U>(PhantomData<fn() -> U>);

impl<U: Authenticatable> LinkUsers<U> {
    #[must_use]
    pub fn new() -> Self {
        Self(PhantomData)
    }
}

impl<U: Authenticatable> Default for LinkUsers<U> {
    fn default() -> Self {
        Self::new()
    }
}

impl<U: Authenticatable> ServiceProvider for LinkUsers<U> {
    fn register(&self, app: &mut Registrar) {
        app.instance(UserLinker {
            resolve: Some(user_id_of::<U>),
        });
    }
}

fn user_id_of<U: Authenticatable>(request: &Request) -> LinkFuture<'_> {
    Box::pin(async move {
        let user: Option<U> = request.user().await?;

        Ok(
            match user.map(|user| serde_json::to_value(user.auth_id())).transpose()? {
                None | Some(Value::Null) => None,
                Some(Value::String(id)) => Some(id),
                Some(id) => Some(id.to_string()),
            },
        )
    })
}

/// Accepted service names by category.
pub type AcceptedServices = BTreeMap<String, Vec<String>>;

/// One recorded consent decision. Rows are append-only: updates are rejected.
#[model(hooks)]
pub struct ConsentLog {
    pub id: i64,
    pub consent_id: String,
    /// The signed-in user's ID as text, so integer, UUID and ULID keys all fit.
    pub user_id: Option<String>,
    pub action: String,
    pub accept_type: String,
    pub accepted_categories: DbJson<Vec<String>>,
    pub rejected_categories: DbJson<Vec<String>>,
    pub accepted_services: Option<DbJson<AcceptedServices>>,
    #[default]
    pub revision: i64,
    pub policy_version: Option<String>,
    pub policy_hash: Option<String>,
    pub language_code: Option<String>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub payload: Value,
    pub idempotency_key: Option<String>,
    pub created_at: Timestamp,
}

impl Hooks for ConsentLog {
    async fn updating(&mut self, _changes: &Changes<Self>) -> laravel::Result<()> {
        Err(laravel::abort_with(
            500,
            "Consent logs are append-only and cannot be updated.",
        ))
    }
}

#[factory(ConsentLog)]
pub struct ConsentLogFactory;

impl ConsentLogFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ConsentLog> {
        create!(ConsentLog {
            consent_id: fake.alphanumeric(32),
            action: "first_consent",
            accept_type: "all",
            accepted_categories: DbJson(vec!["necessary".to_owned(), "analytics".to_owned()]),
            rejected_categories: DbJson(Vec::<String>::new()),
            payload: json!({}),
        })
    }
}

#[laravel::input]
#[validate(anyone)]
#[serde(rename_all = "camelCase")]
struct ConsentInput {
    #[validate(required, one_of("first_consent", "change"))]
    action: String,
    #[validate(required, max_length(64))]
    consent_id: String,
    #[validate(min_value(0))]
    revision: u32,
    #[validate(required, one_of("all", "custom", "necessary"))]
    accept_type: String,
    accepted_categories: Vec<String>,
    rejected_categories: Vec<String>,
    accepted_services: Option<AcceptedServices>,
    #[validate(max_length(12))]
    language_code: Option<String>,
    /// A JSON object or list, like PHP's `required|array`. Checked in `check_input`.
    payload: Option<Value>,
    #[validate(max_length(64))]
    idempotency_key: Option<String>,
    /// The CSRF token. `PreventRequestForgery` reads it, and validation accepts and ignores it.
    #[serde(rename = "_token")]
    _token: Option<String>,
}

pub(crate) fn register(app: &mut Registrar, config: &CookieConsentConfig) {
    app.migrations().add(migrations());
    // `LinkUsers` replaces this when the application adds it after the main provider.
    app.instance(UserLinker { resolve: None });

    let logging = &config.logging;
    if !logging.enabled {
        return;
    }

    let (csrf, rate_limit) = (logging.csrf, logging.rate_limit);
    app.routing().web(move |route| {
        let log = route
            .post("/cookie-consent/log", store)
            .middleware(LimitBody::bytes(MAX_BODY_BYTES));
        // Zero limits fail the boot check; `Throttle::per` would panic on them first.
        if let Some(limit) = rate_limit.filter(|limit| limit.attempts > 0 && limit.per_minutes > 0) {
            log.middleware(
                Throttle::per(limit.attempts, i64::from(limit.per_minutes).minutes()).bucket(THROTTLE_BUCKET),
            );
        }
        if !csrf {
            log.without_middleware::<PreventRequestForgery>();
        }
    });
}

/// Records a consent decision posted by the banner script.
pub(crate) async fn store(
    config: Section<CookieConsentConfig>,
    translations: Inject<Translations>,
    linker: Inject<UserLinker>,
    request: Request,
) -> laravel::Result<Response> {
    let logging = &config.logging;

    if !request.header("content-type").is_some_and(is_json_media_type) {
        return Err(laravel::abort_with(415, "Consent payload must be JSON."));
    }

    let input: ConsentInput = request.validate().await?;
    check_input(&config, &input)?;

    if let Some(key) = &input.idempotency_key
        && ConsentLog::query()
            .filter(ConsentLog::idempotency_key.eq(key.as_str()))
            .exists()
            .await?
    {
        return Ok(duplicate());
    }

    let ip = request.ip().to_string();
    let ip_address = match logging.capture_ip {
        IpCapture::Raw => Some(ip),
        IpCapture::Hashed => {
            let salt = logging.ip_hash_salt.as_deref().unwrap_or_default();
            Some(hex::encode(Sha256::digest(format!("{ip}{salt}"))))
        }
        IpCapture::Off => None,
    };
    let user_agent = logging.capture_user_agent.then(|| {
        request
            .header("user-agent")
            .unwrap_or_default()
            .chars()
            .take(1000)
            .collect::<String>()
    });
    let user_id = if logging.link_user {
        current_user_id(&linker, &request).await?
    } else {
        None
    };

    let locale = input
        .language_code
        .as_deref()
        .and_then(|code| translations.get(Group::CookieConsent, code))
        .map_or(config.fallback_locale.as_str(), |(locale, _)| locale);

    let created = create!(ConsentLog {
        consent_id: input.consent_id,
        user_id,
        action: input.action,
        accept_type: input.accept_type,
        accepted_categories: DbJson(input.accepted_categories),
        rejected_categories: DbJson(input.rejected_categories),
        accepted_services: input.accepted_services.map(DbJson),
        revision: i64::from(input.revision),
        policy_version: logging.policy_version.clone(),
        policy_hash: policy_hash(&config, &translations, locale),
        language_code: input.language_code,
        ip_address,
        user_agent,
        payload: input.payload.unwrap_or_default(),
        idempotency_key: input.idempotency_key,
    })
    .await;

    match created {
        Ok(_) => Ok((StatusCode::CREATED, Json(json!({ "ok": true }))).into_response()),
        // A concurrent request with the same idempotency key won the race.
        Err(error) if laravel::db::is_unique_violation(&error) => Ok(duplicate()),
        Err(error) => Err(error),
    }
}

fn duplicate() -> Response {
    (StatusCode::OK, Json(json!({ "ok": true, "duplicate": true }))).into_response()
}

/// A media type that ends in `/json` or carries a `+json` suffix, like PHP's `isJson()`. Parameters are ignored.
fn is_json_media_type(value: &str) -> bool {
    let media_type = value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();

    media_type.ends_with("/json") || media_type.contains("+json")
}

/// Checks what the input rules can't: category names the banner config declares (PHP's `Rule::in`), service
/// names of at most 64 characters, and a payload that is a non-empty JSON object or list (PHP's `required|array`).
fn check_input(config: &CookieConsentConfig, input: &ConsentInput) -> laravel::Result<()> {
    let known = config.options.get("categories").and_then(Value::as_object);
    let mut errors = laravel::validation::InvalidInput::new();

    for (field, names) in [
        ("acceptedCategories", &input.accepted_categories),
        ("rejectedCategories", &input.rejected_categories),
    ] {
        for (index, name) in names.iter().enumerate() {
            if !known.is_some_and(|known| known.contains_key(name)) {
                errors.add(
                    format!("{field}.{index}"),
                    format!("The {field}.{index} field is invalid."),
                );
            }
        }
    }

    for (category, services) in input.accepted_services.iter().flatten() {
        for (index, service) in services.iter().enumerate() {
            if service.chars().count() > MAX_SERVICE_NAME_CHARS {
                let field = format!("acceptedServices.{category}.{index}");
                errors.add(
                    field.clone(),
                    format!("The {field} field must not be greater than {MAX_SERVICE_NAME_CHARS} characters."),
                );
            }
        }
    }

    let filled = match &input.payload {
        Some(Value::Object(map)) => !map.is_empty(),
        Some(Value::Array(list)) => !list.is_empty(),
        _ => false,
    };
    if !filled {
        errors.add("payload", "The payload field must be an array.");
    }

    if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
}

/// The signed-in user's ID, resolved by the application's guard. `None` unless [`LinkUsers`] is registered.
async fn current_user_id(linker: &UserLinker, request: &Request) -> laravel::Result<Option<String>> {
    match linker.resolve {
        Some(resolve) => resolve(request).await,
        None => Ok(None),
    }
}

#[allow(clippy::unnecessary_wraps)]
fn policy_hash(config: &CookieConsentConfig, translations: &Translations, locale: &str) -> Option<String> {
    Some(crate::render::policy_hash(config, translations, locale))
}
