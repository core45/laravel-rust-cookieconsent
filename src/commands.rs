//! `cookieconsent:export` and `cookieconsent:prune`.

use std::fmt::Write as _;

use laravel::console::{Console, clap};
use laravel::container::Registrar;
use laravel::stream::TryStreamExt;
use laravel::time::{
    Dates, Timestamp, ToSpan,
    civil::{Date, DateTime},
};
use serde_json::Value;

use crate::CookieConsentConfig;
use crate::log::ConsentLog;

const EXPORT_COLUMNS: [&str; 17] = [
    "id",
    "consent_id",
    "user_id",
    "action",
    "accept_type",
    "accepted_categories",
    "rejected_categories",
    "accepted_services",
    "revision",
    "policy_version",
    "policy_hash",
    "language_code",
    "ip_address",
    "user_agent",
    "payload",
    "idempotency_key",
    "created_at",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Format {
    /// One JSON object per line.
    Json,
    Csv,
}

/// Export consent logs as evidence (JSON lines or CSV to stdout).
#[derive(clap::Parser)]
#[command(name = "cookieconsent:export")]
pub struct ExportConsent {
    /// Only rows for this user ID.
    #[arg(long)]
    user: Option<String>,
    /// Only rows for this orestbida consent ID.
    #[arg(long)]
    consent_id: Option<String>,
    /// Only rows created on or after this date, datetime (UTC) or RFC 3339 timestamp.
    #[arg(long)]
    from: Option<String>,
    /// Only rows created on or before this date, datetime (UTC) or RFC 3339 timestamp. A date alone includes the whole day.
    #[arg(long)]
    to: Option<String>,
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
}

#[laravel::console::command]
impl ExportConsent {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let mut query = ConsentLog::query().order_by(ConsentLog::id);

        if let Some(consent_id) = &self.consent_id {
            query = query.filter(ConsentLog::consent_id.eq(consent_id.as_str()));
        }
        if let Some(user) = &self.user {
            query = query.filter(ConsentLog::user_id.eq(user.as_str()));
        }
        for (value, is_end) in [(&self.from, false), (&self.to, true)] {
            let Some(value) = value else { continue };
            let Some(bound) = parse_bound(value, is_end) else {
                console.error(format!(
                    "Invalid date \"{value}\". Use YYYY-MM-DD, YYYY-MM-DD HH:MM:SS (UTC) or an RFC 3339 timestamp such as 2026-07-08T10:00:00+02:00."
                ));
                return Ok(1);
            };
            query = query.filter(if is_end {
                ConsentLog::created_at.le(bound)
            } else {
                ConsentLog::created_at.ge(bound)
            });
        }

        let mut header_written = false;
        let mut pages = query.chunk_by_id(500);

        while let Some(logs) = pages.try_next().await? {
            for log in logs {
                let Value::Object(row) = serde_json::to_value(&log)? else {
                    continue;
                };

                match self.format {
                    Format::Json => console.line(serde_json::to_string(&row)?),
                    Format::Csv => {
                        if !header_written {
                            console.line(csv_line(EXPORT_COLUMNS.iter().map(|column| (*column).to_owned())));
                            header_written = true;
                        }
                        console.line(csv_line(
                            EXPORT_COLUMNS.iter().map(|column| csv_value(row.get(*column))),
                        ));
                    }
                }
            }
        }

        Ok(0)
    }
}

/// Delete consent logs older than `logging.retention_days` (no-op when unset).
#[derive(clap::Parser)]
#[command(name = "cookieconsent:prune")]
pub struct PruneConsent;

#[laravel::console::command]
impl PruneConsent {
    async fn handle(
        self,
        config: laravel::config::Section<CookieConsentConfig>,
        console: &mut Console,
    ) -> laravel::Result<()> {
        let Some(days) = config.logging.retention_days else {
            console.info("Retention is disabled (logging.retention_days is not set); nothing pruned.");
            return Ok(());
        };

        let cutoff = laravel::now().minus(i64::from(days).days()).timestamp();
        let deleted = ConsentLog::query()
            .filter(ConsentLog::created_at.lt(cutoff))
            .delete()
            .await?;

        console.info(format!("Pruned {deleted} consent log(s)."));

        Ok(())
    }
}

pub(crate) fn register(app: &mut Registrar, config: &CookieConsentConfig) {
    app.commands().add::<ExportConsent>();
    app.commands().add::<PruneConsent>();

    if config.logging.enabled && config.logging.retention_days.is_some() {
        app.schedule().command("cookieconsent:prune").daily();
    }
}

/// An RFC 3339 timestamp (with `Z` or an offset) is used as is. A date alone means the start of that day, or the
/// end of it for an upper bound. A datetime without an offset is read as UTC.
fn parse_bound(value: &str, is_end: bool) -> Option<Timestamp> {
    let value = value.trim();
    if let Ok(timestamp) = value.parse::<Timestamp>() {
        return Some(timestamp);
    }

    let datetime = match value.parse::<Date>() {
        Ok(date) if is_end => date.at(23, 59, 59, 999_999_999),
        Ok(date) => date.at(0, 0, 0, 0),
        Err(_) => value.parse::<DateTime>().ok()?,
    };

    Some(datetime.in_tz("UTC").ok()?.timestamp())
}

fn csv_value(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => neutralize(text),
        Some(other) => neutralize(&other.to_string()),
    }
}

/// Makes a cell safe to open in a spreadsheet and to print in a terminal. A cell that starts with `=`, `+`, `-`,
/// `@`, tab or CR gets a leading `'` (OWASP CSV injection guidance). Control characters other than newline and
/// tab, such as ESC, become visible `\u{..}` escapes so they never reach the terminal.
fn neutralize(text: &str) -> String {
    let mut cell = String::with_capacity(text.len());
    if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        cell.push('\'');
    }
    for character in text.chars() {
        if character.is_control() && !matches!(character, '\n' | '\t') {
            let _ = write!(cell, "\\u{{{:04x}}}", u32::from(character));
        } else {
            cell.push(character);
        }
    }

    cell
}

/// Quotes a field the way PHP's `fputcsv` does: when it holds a delimiter, quote, newline, tab or space.
fn csv_line(fields: impl Iterator<Item = String>) -> String {
    fields
        .map(|field| {
            if field.contains([',', '"', '\n', '\r', '\t', ' ']) {
                format!("\"{}\"", field.replace('"', "\"\""))
            } else {
                field
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}
