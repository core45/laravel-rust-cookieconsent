# laravel-rust-cookieconsent

Cookie consent for [Laravel for Rust](https://github.com/laravel/laravel-rust) 0.2: the [orestbida/cookieconsent](https://cookieconsent.orestbida.com) banner, server-side consent checks, click-to-load embeds, and an append-only consent log. A Rust port of the PHP package `core45/laravel-cookieconsent`.

Community package, not affiliated with Laravel.

## Installation

```shell
cargo add laravel-rust-cookieconsent
```

The library is imported as `cookieconsent`.

Register the provider in `src/app.rs`. Add `LinkUsers` too if consent log rows should record the signed-in user. It must come **after** `CookieConsentServiceProvider`, or the main provider replaces it and `user_id` stays `NULL`:

```rust
Application::configure()
    .with_providers(|providers| {
        providers.add(cookieconsent::CookieConsentServiceProvider);
        providers.add(cookieconsent::LinkUsers::<User>::new());
    })
```

The package ships a `consent_logs` migration. Run `laravel migrate`.

## Showing the banner

Call the template function in `<head>`. In an Inertia app, that is `resources/views/app.html`:

```html
<head>
    {{ cookieconsent_scripts() }}
</head>
```

Template functions (the PHP package's Blade directives):

| Blade | MiniJinja |
| --- | --- |
| `@cookieconsent` | `{{ cookieconsent_scripts() }}` |
| `@cookiescript('analytics', 'https://..')` | `{{ cookiescript("analytics", "https://..") }}` |
| `@cookiescript('analytics') .. @endcookiescript` | `{% filter cookiescript("analytics") %}..{% endfilter %}` |
| `@consent('analytics') .. @endconsent` | `{% if consent("analytics") %}..{% endif %}` |
| `@cookiepreferences` | `{{ cookie_preferences() }}` or `{{ cookie_preferences("Label", {"class": "btn"}) }}` |
| `@iframemanager` | `{{ cookieconsent_iframemanager() }}` |
| `@iframe('youtube', $id)` | `{{ iframe("youtube", id, {"autoscale": true}) }}` |

To change the banner config in JavaScript before it starts (PHP's `@push('cookieconsent:config')`), add a `<script>` after `cookieconsent_scripts()` that edits the global `config` object. The banner starts at `DOMContentLoaded`.

`cookieconsent_scripts` and `cookieconsent_iframemanager` take an optional locale (`{{ cookieconsent_scripts("de") }}`). `cookiescript` takes optional extra attributes as a map.

The same HTML is available from Rust in `cookieconsent::render` (`scripts`, `iframemanager`, `script_tag`, `preferences_button`, `iframe_tag`).

## Language

Laravel for Rust 0.2 has no locale API. The banner uses `fallback_locale` (default `en`) unless a middleware picks the visitor's language:

```rust
#[middleware]
pub async fn locale(request: Request, next: Next) -> laravel::Result<Response> {
    cookieconsent::use_locale("de");
    Ok(next.run(request).await)
}
```

`pt-BR` falls back to `pt`, then to `fallback_locale`. Override or add text with `translation_overrides`.

## Reading consent on the server

```rust
use cookieconsent::{Consent, RequireConsent};

pub async fn show(request: Request) -> String {
    let consent = Consent::of(&request);
    format!("analytics allowed: {}", consent.has("analytics"))
}

route.get("/stats", stats::index).middleware(RequireConsent::category("analytics")); // 403 otherwise
```

The consent cookie is plaintext so the banner script can read it. The provider adds a global middleware that reads it before `EncryptCookies` drops it, so no `EncryptCookies::except` setup is needed. `request.cookie("cc_cookie")` stays `None`; use `Consent::of`.

For Inertia pages, share the categories from your `HandleInertiaRequests` middleware:

```rust
async fn share(&self, request: &Request) -> laravel::Result<Props> {
    Ok(props! {
        consent => cookieconsent::Consent::of(request).categories(),
    })
}
```

## Configuration

Change `cookieconsent::CookieConsentConfig` in `src/app.rs`:

```rust
.with_config(|config, _| {
    let consent = config.section_mut::<cookieconsent::CookieConsentConfig>();
    consent.options["revision"] = serde_json::json!(2);
    consent.logging.policy_version = Some("2026-12".to_owned());
    consent.defer_assets = true;
})
```

- `options`: passed straight to `CookieConsent.run()` (`mode`, `revision`, `guiOptions`, `categories`, ...). Use `cookieconsent::regex("^_ga", "")` for RegExp cookie names.
- `cookie`: name, expiry, domain, path, sameSite, secure.
- `translations`, `fallback_locale`, `translation_overrides`, `translations_override`.
- `defer_assets`: load the library without blocking the first render.
- `logging`: `enabled`, `csrf`, `capture_ip` (`Raw`, `Hashed` with `COOKIECONSENT_IP_SALT`, `Off`), `capture_user_agent`, `link_user`, `policy_version`, `retention_days`, `rate_limit`.
- `iframemanager`: `enabled` and `services`.

Invalid configuration stops the application at boot with a message naming the field.

## Consent log

The banner posts each decision to `POST /cookie-consent/log`. Rows record the categories, a hash of the exact banner config the visitor saw (`policy_hash`), the policy version, IP and user agent per config, and the user when `LinkUsers` is registered.

- `laravel cookieconsent:export [--user ID] [--consent-id ID] [--from DATE] [--to DATE] [--format json|csv]`
- `laravel cookieconsent:prune` deletes rows older than `logging.retention_days`. It is scheduled daily when retention is set.

Set `trust_proxies` in the application when it runs behind a load balancer, so rate limiting and IP capture see the visitor's IP.

## Differences from the PHP package

- Translations are overridden in config, not published PHP files. In merge mode a list replaces the bundled list whole.
- `useLocalStorage` is not supported: the server reads consent from the cookie.
- `csp_nonce` is gone: the framework's CSP nonce is used automatically.
- The user is stored as a nullable string `user_id` (no morph type). Linking needs `LinkUsers::<User>`.
- `capture_ip = Hashed` without a salt stops the boot instead of hashing with an empty salt.
- No Filament resource.

## Bundled assets

`public/` holds unmodified builds of [orestbida/cookieconsent](https://github.com/orestbida/cookieconsent) 3.3.0 and [orestbida/iframemanager](https://github.com/orestbida/iframemanager) 1.3.0, both MIT-licensed by Orest Bida. They are served under `/vendor/cookieconsent/`. An application can replace one by placing a file in its own `public/vendor/cookieconsent/`.

`resources/lang/{locale}/{cookieconsent,iframemanager}.json` holds the banner text for 22 locales, converted from the PHP package's language files.

## Features

- `minijinja` (default): the template functions. Inertia-only apps that render nothing through MiniJinja can use `default-features = false`.

## Development

`laravel-rust` 0.2.0 doesn't compile with `database` alone; it needs one driver feature. An application always brings one, so the package doesn't pick a driver itself. To check the crate on its own, add a driver:

```shell
cargo check --lib --features laravel-rust/database-sqlite
cargo test   # dev-dependencies enable database-sqlite; tests use in-memory SQLite
```
