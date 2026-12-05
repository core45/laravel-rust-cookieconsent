mod common;

use laravel::db::{self, values};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

fn builder(retention_days: Option<u32>) -> ApplicationBuilder {
    common::configure_database().with_config(move |config, _| {
        config
            .section_mut::<cookieconsent::CookieConsentConfig>()
            .logging
            .retention_days = retention_days;
    })
}

fn create() -> Application {
    builder(Some(30)).create()
}

fn create_without_retention() -> Application {
    builder(None).create()
}

async fn insert(consent_id: &str, user_id: Option<&str>, created_at: &str) {
    db::table("consent_logs")
        .insert(values! {
            consent_id: consent_id,
            user_id: user_id,
            action: "first_consent",
            accept_type: "all",
            accepted_categories: "[\"necessary\"]",
            rejected_categories: "[]",
            payload: "{}",
            ip_address: "203.0.113.9",
            user_agent: "Agent, with \"quotes\"",
            created_at: created_at,
        })
        .await
        .expect("the row inserts");
}

#[laravel::test(app = create)]
async fn prune_deletes_only_rows_older_than_the_retention(app: Application) {
    let now = laravel::now();
    let old = now.minus(31.days()).timestamp().to_string();
    let fresh = now.minus(29.days()).timestamp().to_string();
    insert("old", None, &old).await;
    insert("fresh", None, &fresh).await;

    app.command("cookieconsent:prune")
        .await
        .assert_successful()
        .assert_error_output_contains("Pruned 1 consent log(s).");

    app.assert_database_count("consent_logs", 1).await;
    app.assert_database_has("consent_logs", json!({ "consent_id": "fresh" }))
        .await;
}

#[laravel::test(app = create_without_retention)]
async fn prune_does_nothing_without_a_retention(app: Application) {
    insert("old", None, "2000-01-01T00:00:00Z").await;

    app.command("cookieconsent:prune")
        .await
        .assert_successful()
        .assert_error_output_contains("Retention is disabled");

    app.assert_database_count("consent_logs", 1).await;
}

#[laravel::test(app = create)]
async fn export_writes_json_lines(app: Application) {
    insert("one", Some("7"), "2026-07-08T10:00:00Z").await;
    insert("two", None, "2026-07-09T10:00:00Z").await;

    app.command("cookieconsent:export")
        .await
        .assert_successful()
        .assert_output_contains("\"consent_id\":\"one\"")
        .assert_output_contains("\"consent_id\":\"two\"");

    app.command("cookieconsent:export --user 7")
        .await
        .assert_output_contains("\"consent_id\":\"one\"")
        .assert_output_missing("\"consent_id\":\"two\"");

    app.command("cookieconsent:export --consent-id two")
        .await
        .assert_output_missing("\"consent_id\":\"one\"")
        .assert_output_contains("\"consent_id\":\"two\"");
}

#[laravel::test(app = create)]
async fn export_filters_by_date_and_includes_the_whole_to_day(app: Application) {
    insert("one", None, "2026-07-08T10:00:00Z").await;
    insert("two", None, "2026-07-09T10:00:00Z").await;

    app.command("cookieconsent:export --from 2026-07-09")
        .await
        .assert_output_missing("\"consent_id\":\"one\"")
        .assert_output_contains("\"consent_id\":\"two\"");

    app.command("cookieconsent:export --to 2026-07-08")
        .await
        .assert_output_contains("\"consent_id\":\"one\"")
        .assert_output_missing("\"consent_id\":\"two\"");

    app.command("cookieconsent:export --to nonsense").await.assert_failed();
}

#[laravel::test(app = create)]
async fn export_accepts_rfc_3339_timestamps_with_offsets_and_z(app: Application) {
    insert("one", None, "2026-07-08T10:00:00Z").await;

    // 10:00+02:00 is 08:00Z, so "one" (10:00Z) is after it and before 10:00Z+... boundaries.
    app.command("cookieconsent:export --from 2026-07-08T10:00:00+02:00")
        .await
        .assert_successful()
        .assert_output_contains("\"consent_id\":\"one\"");
    app.command("cookieconsent:export --to 2026-07-08T10:00:00+02:00")
        .await
        .assert_successful()
        .assert_output_missing("\"consent_id\":\"one\"");
    app.command("cookieconsent:export --from 2026-07-08T10:00:00Z")
        .await
        .assert_output_contains("\"consent_id\":\"one\"");
    app.command("cookieconsent:export --from 2026-07-08T10:00:01Z")
        .await
        .assert_output_missing("\"consent_id\":\"one\"");
}

#[laravel::test(app = create)]
async fn csv_cells_cannot_inject_formulas_or_terminal_escapes(app: Application) {
    insert("=SUM(1)", None, "2026-07-08T10:00:00Z").await;
    db::table("consent_logs")
        .insert(values! {
            consent_id: "esc",
            action: "first_consent",
            accept_type: "all",
            accepted_categories: "[]",
            rejected_categories: "[]",
            payload: "{}",
            user_agent: "\u{1b}[31mred\r@x",
            created_at: "2026-07-08T10:00:00Z",
        })
        .await
        .expect("the row inserts");

    app.command("cookieconsent:export --format csv")
        .await
        .assert_successful()
        .assert_output_contains("'=SUM(1)")
        .assert_output_contains("\\u{001b}[31mred\\u{000d}@x")
        .assert_output_missing("\u{1b}");
}

#[laravel::test(app = create)]
async fn export_writes_csv_with_a_header_and_quoting(app: Application) {
    insert("one", None, "2026-07-08T10:00:00Z").await;

    app.command("cookieconsent:export --format csv")
        .await
        .assert_successful()
        .assert_output_contains("id,consent_id,user_id,action,accept_type")
        .assert_output_contains("\"Agent, with \"\"quotes\"\"\"")
        .assert_output_contains("\"[\"\"necessary\"\"]\"");

    app.command("cookieconsent:export --format xml").await.assert_failed();
}
