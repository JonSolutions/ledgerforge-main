//! Typed command-line parsing and local ledger command execution.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};

use configuration::{Config, ConfigLoader, LoadError};
use domain::{
    AccountKind, AuditEventId, CalendarDate, DebitOrCredit, JournalTransactionId, Timestamp,
};
use http_api::ServerError;
use persistence::{ConnectionManager, LedgerRepository, MigrationReport, StorageError};
use service::{
    AccountCursor, AuditEventCursor, CurrencyCursor, JournalHistoryCursor, LedgerService,
    PostingInput, ServiceError,
};
use thiserror::Error;

/// The executable name used in all user-facing guidance.
pub const BIN_NAME: &str = "ledgerforge";

/// Administrative, resource, lifecycle, operation, and history command input.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Serve,
    Migrate,
    ConfigCheck,
    CurrencyCreate {
        code: String,
        name: String,
        minor_unit_scale: u8,
    },
    CurrencyGet {
        code: String,
    },
    CurrencyList {
        page_size: Option<usize>,
        after: Option<String>,
    },
    AccountCreate {
        id: String,
        code: String,
        name: String,
        kind: AccountKind,
        parent_id: Option<String>,
    },
    AccountGet {
        id: String,
    },
    AccountList {
        page_size: Option<usize>,
        after: Option<String>,
    },
    JournalPost {
        id: String,
        occurred_at: (i32, u8, u8),
        postings: Vec<PostingInput>,
    },
    JournalGet {
        id: String,
    },
    JournalDraft {
        id: String,
        occurred_at: (i32, u8, u8),
        postings: Vec<PostingInput>,
    },
    JournalPostDraft {
        id: String,
    },
    JournalVoid {
        id: String,
    },
    JournalHistory {
        page_size: Option<usize>,
        after: Option<String>,
    },
    PeriodCreate {
        id: String,
        start: (i32, u8, u8),
        end: (i32, u8, u8),
    },
    PeriodGet {
        id: String,
    },
    PeriodClose {
        id: String,
    },
    PeriodReopen {
        id: String,
    },
    ReconciliationCreate {
        id: String,
        account_id: String,
        currency_code: String,
        statement_minor_units: i64,
        as_of: (i32, u8, u8),
    },
    ReconciliationGet {
        id: String,
    },
    ReconciliationCompare {
        id: String,
        currency_code: String,
        minor_units: i64,
    },
    AuditRecord {
        id: String,
        recorded_at: u64,
        actor_id: String,
        summary: String,
    },
    AuditGet {
        id: String,
    },
    AuditList {
        page_size: Option<usize>,
        after: Option<String>,
    },
    AccountBalance {
        id: String,
    },
    TrialBalance {
        currency_code: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Invocation {
    Help,
    Version,
    Run(Cli),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OutputFormat {
    #[default]
    Human,
    Json,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cli {
    pub command: Command,
    pub config_file: Option<PathBuf>,
    pub config_arguments: Vec<String>,
    pub output_format: OutputFormat,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ParseError {
    #[error("a command is required")]
    MissingCommand,
    #[error("unknown command '{0}'")]
    UnknownCommand(String),
    #[error("unexpected argument '{0}'")]
    UnexpectedArgument(String),
    #[error("--config requires a path")]
    MissingConfigPath,
    #[error("--config may be supplied only once")]
    DuplicateConfigPath,
    #[error("option '--{0}' is required")]
    MissingOption(String),
    #[error("option '--{0}' may be supplied only once")]
    DuplicateOption(String),
    #[error("option '--{0}' requires a value")]
    MissingOptionValue(String),
    #[error("invalid value for '--{option}': {reason}")]
    InvalidOption { option: String, reason: String },
}

#[derive(Debug, Error)]
pub enum AdminError {
    #[error("configuration is invalid: {0}")]
    Configuration(#[from] LoadError),
    #[error("database administration failed: {0}")]
    Storage(#[from] StorageError),
    #[error("ledger command failed: {0}")]
    Service(#[from] ServiceError),
    #[error("HTTP administration failed: {0}")]
    Server(#[from] ServerError),
    #[error("the selected command is not a primary-resource command")]
    NotResourceCommand,
    #[error("the history cursor is invalid; use the exact next_cursor from a previous page")]
    InvalidHistoryCursor,
    #[error("standard input is invalid: {0}")]
    StandardInput(String),
    #[error("JSON output serialization failed")]
    JsonOutput,
}

pub const MAX_STANDARD_INPUT_BYTES: usize = 1_048_576;

/// Replace each `--posting -`/`--posting=-` occurrence with newline-delimited
/// posting records read once from standard input. Input is bounded before it
/// is allocated and must be UTF-8; empty lines are ignored.
pub fn expand_standard_input<R: Read>(
    args: &[String],
    reader: R,
) -> Result<Vec<String>, AdminError> {
    let uses_stdin = args.windows(2).any(|pair| pair == ["--posting", "-"])
        || args.iter().any(|arg| arg == "--posting=-");
    if !uses_stdin {
        return Ok(args.to_vec());
    }
    let mut bytes = Vec::new();
    reader
        .take(MAX_STANDARD_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AdminError::StandardInput("could not be read".to_string()))?;
    if bytes.len() > MAX_STANDARD_INPUT_BYTES {
        return Err(AdminError::StandardInput(format!(
            "input exceeds the {MAX_STANDARD_INPUT_BYTES}-byte limit"
        )));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| AdminError::StandardInput("input must be valid UTF-8".to_string()))?;
    let postings: Vec<_> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if postings.is_empty() {
        return Err(AdminError::StandardInput(
            "at least one non-empty posting record is required".to_string(),
        ));
    }
    let mut expanded = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--posting=-" {
            for posting in &postings {
                expanded.extend(["--posting".to_string(), (*posting).to_string()]);
            }
            index += 1;
        } else if args[index] == "--posting" && args.get(index + 1).is_some_and(|v| v == "-") {
            for posting in &postings {
                expanded.extend(["--posting".to_string(), (*posting).to_string()]);
            }
            index += 2;
        } else {
            expanded.push(args[index].clone());
            index += 1;
        }
    }
    Ok(expanded)
}

pub fn format_success(format: OutputFormat, output: String) -> Result<String, AdminError> {
    match format {
        OutputFormat::Human => Ok(output),
        OutputFormat::Json => serde_json::to_string(&serde_json::json!({
            "result": output.trim_end_matches('\n')
        }))
        .map(|value| format!("{value}\n"))
        .map_err(|_| AdminError::JsonOutput),
    }
}

pub fn format_error(code: &str, message: &str) -> String {
    serde_json::to_string(&serde_json::json!({
        "error": { "code": code, "message": message }
    }))
    .unwrap_or_else(|_| {
        "{\"error\":{\"code\":\"serialization_failed\",\"message\":\"error output serialization failed\"}}"
            .to_string()
    })
        + "\n"
}

pub fn requests_json(args: &[String]) -> bool {
    args.windows(2).any(|pair| pair == ["--output", "json"])
        || args.iter().any(|arg| arg == "--output=json")
}

const CONFIG_OPTIONS: &[&str] = &[
    "database-path",
    "http-listen-addr",
    "http-request-body-limit",
    "max-concurrent-requests",
    "shutdown-timeout-ms",
    "default-page-size",
];

/// Parse arguments excluding `argv[0]`.
pub fn parse(args: &[String]) -> Result<Invocation, ParseError> {
    let Some(first) = args.first() else {
        return Err(ParseError::MissingCommand);
    };
    if matches!(first.as_str(), "-h" | "--help" | "help") {
        return if args.len() == 1 {
            Ok(Invocation::Help)
        } else {
            Err(ParseError::UnexpectedArgument(args[1].clone()))
        };
    }
    if matches!(first.as_str(), "-V" | "--version") {
        return if args.len() == 1 {
            Ok(Invocation::Version)
        } else {
            Err(ParseError::UnexpectedArgument(args[1].clone()))
        };
    }

    let (command_words, start) = command_words(args)?;
    let mut config_file = None;
    let mut config_arguments = Vec::new();
    let mut output_format = OutputFormat::Human;
    let mut output_seen = false;
    let mut options: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut index = start;
    while index < args.len() {
        let argument = &args[index];
        if !argument.starts_with("--") {
            return Err(ParseError::UnexpectedArgument(argument.clone()));
        }
        let (name, inline) = argument[2..]
            .split_once('=')
            .map_or((&argument[2..], None), |(n, v)| (n, Some(v)));
        let value = match inline {
            Some("") => return Err(ParseError::MissingOptionValue(name.to_string())),
            Some(value) => value.to_string(),
            None => {
                let value = args
                    .get(index + 1)
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| {
                        if name == "config" {
                            ParseError::MissingConfigPath
                        } else {
                            ParseError::MissingOptionValue(name.to_string())
                        }
                    })?;
                index += 1;
                value.clone()
            }
        };
        if name == "output" {
            if output_seen {
                return Err(ParseError::DuplicateOption("output".to_string()));
            }
            output_seen = true;
            output_format = match value.as_str() {
                "human" => OutputFormat::Human,
                "json" => OutputFormat::Json,
                _ => {
                    return Err(ParseError::InvalidOption {
                        option: "output".to_string(),
                        reason: "expected human or json".to_string(),
                    });
                }
            };
        } else if name == "config" {
            if config_file.replace(PathBuf::from(value)).is_some() {
                return Err(ParseError::DuplicateConfigPath);
            }
        } else if CONFIG_OPTIONS.contains(&name) {
            config_arguments.push(format!("--{name}"));
            config_arguments.push(value);
        } else {
            options.entry(name.to_string()).or_default().push(value);
        }
        index += 1;
    }
    let command = build_command(&command_words, &mut options)?;
    if let Some(name) = options.keys().next() {
        return Err(ParseError::UnexpectedArgument(format!("--{name}")));
    }
    Ok(Invocation::Run(Cli {
        command,
        config_file,
        config_arguments,
        output_format,
    }))
}

fn command_words(args: &[String]) -> Result<(String, usize), ParseError> {
    let first = args[0].as_str();
    match first {
        "serve" | "migrate" => Ok((first.to_string(), 1)),
        "config" | "currency" | "account" | "journal" | "period" | "reconciliation" | "audit"
        | "balance" => {
            let sub = args.get(1).ok_or(ParseError::MissingCommand)?;
            if sub.starts_with('-') {
                return Err(ParseError::MissingCommand);
            }
            Ok((format!("{first} {sub}"), 2))
        }
        value if value.starts_with('-') => Err(ParseError::UnexpectedArgument(value.to_string())),
        _ => Err(ParseError::UnknownCommand(first.to_string())),
    }
}

fn take_one(options: &mut BTreeMap<String, Vec<String>>, name: &str) -> Result<String, ParseError> {
    let values = options
        .remove(name)
        .ok_or_else(|| ParseError::MissingOption(name.to_string()))?;
    if values.len() != 1 {
        return Err(ParseError::DuplicateOption(name.to_string()));
    }
    Ok(values[0].clone())
}

fn take_optional(
    options: &mut BTreeMap<String, Vec<String>>,
    name: &str,
) -> Result<Option<String>, ParseError> {
    let Some(values) = options.remove(name) else {
        return Ok(None);
    };
    if values.len() != 1 {
        return Err(ParseError::DuplicateOption(name.to_string()));
    }
    Ok(Some(values[0].clone()))
}

fn number<T: std::str::FromStr>(option: &str, value: String) -> Result<T, ParseError> {
    value.parse().map_err(|_| ParseError::InvalidOption {
        option: option.to_string(),
        reason: "expected a base-10 integer".to_string(),
    })
}

fn build_command(
    words: &str,
    options: &mut BTreeMap<String, Vec<String>>,
) -> Result<Command, ParseError> {
    Ok(match words {
        "serve" => Command::Serve,
        "migrate" => Command::Migrate,
        "config check" => Command::ConfigCheck,
        "currency create" => Command::CurrencyCreate {
            code: take_one(options, "code")?,
            name: take_one(options, "name")?,
            minor_unit_scale: number("minor-unit-scale", take_one(options, "minor-unit-scale")?)?,
        },
        "currency get" => Command::CurrencyGet {
            code: take_one(options, "code")?,
        },
        "currency list" => Command::CurrencyList {
            page_size: take_optional(options, "page-size")?
                .map(|value| number("page-size", value))
                .transpose()?,
            after: take_optional(options, "after")?,
        },
        "account create" => Command::AccountCreate {
            id: take_one(options, "id")?,
            code: take_one(options, "code")?,
            name: take_one(options, "name")?,
            kind: parse_kind(take_one(options, "kind")?)?,
            parent_id: take_optional(options, "parent-id")?,
        },
        "account get" => Command::AccountGet {
            id: take_one(options, "id")?,
        },
        "account list" => Command::AccountList {
            page_size: take_optional(options, "page-size")?
                .map(|value| number("page-size", value))
                .transpose()?,
            after: take_optional(options, "after")?,
        },
        "journal post" => Command::JournalPost {
            id: take_one(options, "id")?,
            occurred_at: parse_date("occurred-at", take_one(options, "occurred-at")?)?,
            postings: parse_postings(
                options
                    .remove("posting")
                    .ok_or_else(|| ParseError::MissingOption("posting".to_string()))?,
            )?,
        },
        "journal get" => Command::JournalGet {
            id: take_one(options, "id")?,
        },
        "journal draft" => Command::JournalDraft {
            id: take_one(options, "id")?,
            occurred_at: parse_date("occurred-at", take_one(options, "occurred-at")?)?,
            postings: parse_postings(
                options
                    .remove("posting")
                    .ok_or_else(|| ParseError::MissingOption("posting".to_string()))?,
            )?,
        },
        "journal post-draft" => Command::JournalPostDraft {
            id: take_one(options, "id")?,
        },
        "journal void" => Command::JournalVoid {
            id: take_one(options, "id")?,
        },
        "journal history" => Command::JournalHistory {
            page_size: take_optional(options, "page-size")?
                .map(|value| number("page-size", value))
                .transpose()?,
            after: take_optional(options, "after")?,
        },
        "period create" => Command::PeriodCreate {
            id: take_one(options, "id")?,
            start: parse_date("start", take_one(options, "start")?)?,
            end: parse_date("end", take_one(options, "end")?)?,
        },
        "period get" => Command::PeriodGet {
            id: take_one(options, "id")?,
        },
        "period close" => Command::PeriodClose {
            id: take_one(options, "id")?,
        },
        "period reopen" => Command::PeriodReopen {
            id: take_one(options, "id")?,
        },
        "reconciliation create" => Command::ReconciliationCreate {
            id: take_one(options, "id")?,
            account_id: take_one(options, "account-id")?,
            currency_code: take_one(options, "currency")?,
            statement_minor_units: number(
                "statement-minor-units",
                take_one(options, "statement-minor-units")?,
            )?,
            as_of: parse_date("as-of", take_one(options, "as-of")?)?,
        },
        "reconciliation get" => Command::ReconciliationGet {
            id: take_one(options, "id")?,
        },
        "reconciliation compare" => Command::ReconciliationCompare {
            id: take_one(options, "id")?,
            currency_code: take_one(options, "currency")?,
            minor_units: number("minor-units", take_one(options, "minor-units")?)?,
        },
        "audit record" => Command::AuditRecord {
            id: take_one(options, "id")?,
            recorded_at: number("recorded-at", take_one(options, "recorded-at")?)?,
            actor_id: take_one(options, "actor-id")?,
            summary: take_one(options, "summary")?,
        },
        "audit get" => Command::AuditGet {
            id: take_one(options, "id")?,
        },
        "audit list" => Command::AuditList {
            page_size: take_optional(options, "page-size")?
                .map(|value| number("page-size", value))
                .transpose()?,
            after: take_optional(options, "after")?,
        },
        "balance account" => Command::AccountBalance {
            id: take_one(options, "id")?,
        },
        "balance trial" => Command::TrialBalance {
            currency_code: take_one(options, "currency")?,
        },
        _ => return Err(ParseError::UnknownCommand(words.to_string())),
    })
}

fn parse_kind(value: String) -> Result<AccountKind, ParseError> {
    match value.as_str() {
        "asset" => Ok(AccountKind::Asset),
        "liability" => Ok(AccountKind::Liability),
        "equity" => Ok(AccountKind::Equity),
        "revenue" => Ok(AccountKind::Revenue),
        "expense" => Ok(AccountKind::Expense),
        _ => Err(ParseError::InvalidOption {
            option: "kind".to_string(),
            reason: "expected asset, liability, equity, revenue, or expense".to_string(),
        }),
    }
}

fn parse_date(option: &str, value: String) -> Result<(i32, u8, u8), ParseError> {
    let parts: Vec<_> = value.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return Err(ParseError::InvalidOption {
            option: option.to_string(),
            reason: "expected YYYY-MM-DD".to_string(),
        });
    }
    Ok((
        number(option, parts[0].to_string())?,
        number(option, parts[1].to_string())?,
        number(option, parts[2].to_string())?,
    ))
}

fn parse_postings(values: Vec<String>) -> Result<Vec<PostingInput>, ParseError> {
    values
        .into_iter()
        .map(|value| {
            let parts: Vec<_> = value.split(',').collect();
            if parts.len() != 5 {
                return Err(ParseError::InvalidOption {
                    option: "posting".to_string(),
                    reason: "expected ID,ACCOUNT_ID,debit|credit,CURRENCY,MINOR_UNITS".to_string(),
                });
            }
            let direction = match parts[2] {
                "debit" => DebitOrCredit::Debit,
                "credit" => DebitOrCredit::Credit,
                _ => {
                    return Err(ParseError::InvalidOption {
                        option: "posting".to_string(),
                        reason: "direction must be debit or credit".to_string(),
                    });
                }
            };
            Ok(PostingInput {
                id: parts[0].to_string(),
                account_id: parts[1].to_string(),
                direction,
                currency_code: parts[3].to_string(),
                minor_units: number("posting", parts[4].to_string())?,
            })
        })
        .collect()
}

pub fn load_config<I>(cli: &Cli, environment: I) -> Result<Config, AdminError>
where
    I: IntoIterator<Item = (String, String)>,
{
    ConfigLoader::load(
        cli.config_file.as_deref(),
        environment,
        &cli.config_arguments,
    )
    .map_err(AdminError::from)
}

pub fn migrate(config: &Config) -> Result<MigrationReport, AdminError> {
    ConnectionManager::new(&config.database.path)
        .migrate()
        .map_err(AdminError::from)
}

/// Initializes process-wide structured tracing for `serve`.
///
/// Verbosity follows the standard `RUST_LOG` environment variable (for
/// example `RUST_LOG=debug`). Log verbosity is an operational preference
/// rather than a validated domain configuration value, so an absent or
/// invalid filter falls back to the `info` default instead of failing
/// startup, and a subscriber that is already installed is left in place.
pub fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .try_init();
}

/// Execute a primary-resource command against configured local storage.
pub fn execute_resource(config: &Config, command: &Command) -> Result<String, AdminError> {
    let manager = ConnectionManager::new(&config.database.path);
    manager.migrate()?;
    let service = LedgerService::new(LedgerRepository::new(manager));
    let mut output = String::new();
    match command {
        Command::CurrencyCreate {
            code,
            name,
            minor_unit_scale,
        } => render_currency(
            &mut output,
            &service.create_currency(code, name, *minor_unit_scale)?,
        ),
        Command::CurrencyGet { code } => render_currency(&mut output, &service.get_currency(code)?),
        Command::CurrencyList { page_size, after } => {
            let after = after
                .as_deref()
                .map(domain::CurrencyCode::parse)
                .transpose()
                .map_err(ServiceError::from)?
                .map(CurrencyCursor::new);
            let page_size = page_size.unwrap_or(config.pagination.default_page_size.get());
            let page = service.list_currencies(page_size, after)?;
            for item in &page.items {
                render_currency(&mut output, item);
            }
            if let Some(cursor) = page.next_cursor {
                writeln!(output, "next_cursor: {}", cursor.code()).ok();
            }
        }
        Command::AccountCreate {
            id,
            code,
            name,
            kind,
            parent_id,
        } => render_account(
            &mut output,
            &service.create_account(id, code, name, *kind, parent_id.as_deref())?,
        ),
        Command::AccountGet { id } => render_account(&mut output, &service.get_account(id)?),
        Command::AccountList { page_size, after } => {
            let after = after
                .as_deref()
                .map(domain::AccountCode::parse)
                .transpose()
                .map_err(ServiceError::from)?
                .map(AccountCursor::new);
            let page_size = page_size.unwrap_or(config.pagination.default_page_size.get());
            let page = service.list_accounts(page_size, after)?;
            for item in &page.items {
                render_account(&mut output, item);
            }
            if let Some(cursor) = page.next_cursor {
                writeln!(output, "next_cursor: {}", cursor.code().as_str()).ok();
            }
        }
        Command::JournalPost {
            id,
            occurred_at,
            postings,
        } => render_journal(
            &mut output,
            &service.post_journal_transaction(
                id,
                postings.clone(),
                occurred_at.0,
                occurred_at.1,
                occurred_at.2,
            )?,
        ),
        Command::JournalGet { id } => {
            render_journal(&mut output, &service.get_journal_transaction(id)?)
        }
        Command::JournalDraft {
            id,
            occurred_at,
            postings,
        } => render_journal(
            &mut output,
            &service.create_draft_journal_transaction(
                id,
                postings.clone(),
                occurred_at.0,
                occurred_at.1,
                occurred_at.2,
            )?,
        ),
        Command::JournalPostDraft { id } => {
            render_journal(&mut output, &service.post_draft_journal_transaction(id)?)
        }
        Command::JournalVoid { id } => {
            render_journal(&mut output, &service.void_journal_transaction(id)?)
        }
        Command::JournalHistory { page_size, after } => {
            let after = after.as_deref().map(parse_journal_cursor).transpose()?;
            let page = service.list_journal_history(
                page_size.unwrap_or(config.pagination.default_page_size.get()),
                after,
            )?;
            for item in &page.items {
                render_journal(&mut output, item);
            }
            if let Some(cursor) = page.next_cursor {
                writeln!(output, "next_cursor: {}", render_journal_cursor(cursor)).ok();
            }
        }
        Command::PeriodCreate { id, start, end } => render_period(
            &mut output,
            &service
                .create_accounting_period(id, start.0, start.1, start.2, end.0, end.1, end.2)?,
        ),
        Command::PeriodGet { id } => {
            render_period(&mut output, &service.get_accounting_period(id)?)
        }
        Command::PeriodClose { id } => {
            render_period(&mut output, &service.close_accounting_period(id)?)
        }
        Command::PeriodReopen { id } => {
            render_period(&mut output, &service.reopen_accounting_period(id)?)
        }
        Command::ReconciliationCreate {
            id,
            account_id,
            currency_code,
            statement_minor_units,
            as_of,
        } => render_reconciliation(
            &mut output,
            &service.create_reconciliation(
                id,
                account_id,
                currency_code,
                *statement_minor_units,
                as_of.0,
                as_of.1,
                as_of.2,
            )?,
        ),
        Command::ReconciliationGet { id } => {
            render_reconciliation(&mut output, &service.get_reconciliation(id)?)
        }
        Command::ReconciliationCompare {
            id,
            currency_code,
            minor_units,
        } => render_reconciliation(
            &mut output,
            &service.compare_reconciliation(id, currency_code, *minor_units)?,
        ),
        Command::AuditRecord {
            id,
            recorded_at,
            actor_id,
            summary,
        } => render_audit(
            &mut output,
            &service.record_audit_event(id, *recorded_at, actor_id, summary)?,
        ),
        Command::AuditGet { id } => render_audit(&mut output, &service.get_audit_event(id)?),
        Command::AuditList { page_size, after } => {
            let after = after.as_deref().map(parse_audit_cursor).transpose()?;
            let page = service.list_audit_events(
                page_size.unwrap_or(config.pagination.default_page_size.get()),
                after,
            )?;
            for item in &page.items {
                render_audit(&mut output, item);
            }
            if let Some(cursor) = page.next_cursor {
                writeln!(output, "next_cursor: {}", render_audit_cursor(cursor)).ok();
            }
        }
        Command::AccountBalance { id } => {
            for money in service.account_balance(id)? {
                writeln!(
                    output,
                    "balance {id} | {} {}",
                    money.currency(),
                    money.minor_units()
                )
                .ok();
            }
        }
        Command::TrialBalance { currency_code } => {
            for (id, money) in service.trial_balance(currency_code)? {
                writeln!(
                    output,
                    "trial-balance {id} | {} {}",
                    money.currency(),
                    money.minor_units()
                )
                .ok();
            }
        }
        Command::Serve | Command::Migrate | Command::ConfigCheck => {
            return Err(AdminError::NotResourceCommand);
        }
    }
    Ok(output)
}

fn render_currency(output: &mut String, currency: &domain::Currency) {
    writeln!(
        output,
        "currency {} | {} | scale {}",
        currency.code(),
        currency.name().as_str(),
        currency.minor_unit_scale()
    )
    .ok();
}
fn render_account(output: &mut String, account: &domain::Account) {
    let parent = account
        .parent_id()
        .map_or_else(|| "-".to_string(), |id| id.to_string());
    writeln!(
        output,
        "account {} | {} | {} | {:?} | parent {}",
        account.id(),
        account.code().as_str(),
        account.name().as_str(),
        account.kind(),
        parent
    )
    .ok();
}
fn render_journal(output: &mut String, journal: &domain::JournalTransaction) {
    let date = journal.occurred_at();
    writeln!(
        output,
        "journal {} | {:?} | {:04}-{:02}-{:02} | {} postings",
        journal.id(),
        journal.status(),
        date.year(),
        date.month(),
        date.day(),
        journal.postings().len()
    )
    .ok();
    for posting in journal.postings() {
        writeln!(
            output,
            "  posting {} | {} | {:?} | {} {}",
            posting.id(),
            posting.account_id(),
            posting.direction(),
            posting.amount().currency(),
            posting.amount().minor_units()
        )
        .ok();
    }
}

fn render_period(output: &mut String, period: &domain::AccountingPeriod) {
    let start = period.start();
    let end = period.end();
    writeln!(
        output,
        "period {} | {:?} | {:04}-{:02}-{:02}..={:04}-{:02}-{:02}",
        period.id(),
        period.status(),
        start.year(),
        start.month(),
        start.day(),
        end.year(),
        end.month(),
        end.day()
    )
    .ok();
}

fn render_reconciliation(output: &mut String, value: &domain::Reconciliation) {
    let date = value.as_of();
    let money = value.statement_balance();
    writeln!(
        output,
        "reconciliation {} | {:?} | account {} | {} {} | {:04}-{:02}-{:02}",
        value.id(),
        value.status(),
        value.account_id(),
        money.currency(),
        money.minor_units(),
        date.year(),
        date.month(),
        date.day()
    )
    .ok();
}

fn render_audit(output: &mut String, event: &domain::AuditEvent) {
    writeln!(
        output,
        "audit {} | {} | {} | {}",
        event.id(),
        event.recorded_at().unix_seconds(),
        event.actor().as_str(),
        event.summary().as_str()
    )
    .ok();
}

fn parse_audit_cursor(value: &str) -> Result<AuditEventCursor, AdminError> {
    let (seconds, id) = value.split_once(',').ok_or_else(invalid_cursor)?;
    let seconds = seconds.parse::<u64>().map_err(|_| invalid_cursor())?;
    Ok(AuditEventCursor::new(
        Timestamp::from_unix_seconds(seconds).map_err(|_| invalid_cursor())?,
        AuditEventId::parse(id).map_err(|_| invalid_cursor())?,
    ))
}

fn render_audit_cursor(cursor: AuditEventCursor) -> String {
    format!("{},{}", cursor.recorded_at().unix_seconds(), cursor.id())
}

fn parse_journal_cursor(value: &str) -> Result<JournalHistoryCursor, AdminError> {
    let (date, id) = value.split_once(',').ok_or_else(invalid_cursor)?;
    let parsed = parse_date("after", date.to_string()).map_err(|_| invalid_cursor())?;
    Ok(JournalHistoryCursor::new(
        CalendarDate::new(parsed.0, parsed.1, parsed.2).map_err(|_| invalid_cursor())?,
        JournalTransactionId::parse(id).map_err(|_| invalid_cursor())?,
    ))
}

fn render_journal_cursor(cursor: JournalHistoryCursor) -> String {
    let date = cursor.occurred_at();
    format!(
        "{:04}-{:02}-{:02},{}",
        date.year(),
        date.month(),
        date.day(),
        cursor.id()
    )
}

fn invalid_cursor() -> AdminError {
    AdminError::InvalidHistoryCursor
}

pub fn usage() -> String {
    format!(
        "{BIN_NAME} {version} - LedgerForge accounting ledger\n\nUSAGE:\n    {BIN_NAME} <COMMAND> [OPTIONS]\n\nCOMMANDS:\n    serve | migrate | config check\n    currency create|get|list | account create|get|list|balance\n    journal post|get|draft|post-draft|void|history\n    period create|get|close|reopen\n    reconciliation create|get|compare\n    audit record|get|list | balance account|trial\n\nRESOURCE OPTIONS:\n    currency create --code CODE --name NAME --minor-unit-scale N\n    account create --id UUID --code CODE --name NAME --kind KIND [--parent-id UUID]\n    journal post|draft --id UUID --occurred-at YYYY-MM-DD --posting ID,ACCOUNT_ID,debit|credit,CURRENCY,MINOR_UNITS (repeat)\n    --posting - reads newline-delimited posting records from standard input\n    period create --id UUID --start YYYY-MM-DD --end YYYY-MM-DD\n    reconciliation create --id UUID --account-id UUID --currency CODE --statement-minor-units N --as-of YYYY-MM-DD\n    audit record --id UUID --recorded-at UNIX_SECONDS --actor-id ID --summary TEXT\n    list|history [--page-size N] [--after CURSOR]\n\nCOMMON OPTIONS:\n    --output human|json | --config PATH | --database-path PATH | --default-page-size N\n    -h, --help | -V, --version\n",
        version = env!("CARGO_PKG_VERSION")
    )
}
pub fn version() -> String {
    format!("{BIN_NAME} {}\n", env!("CARGO_PKG_VERSION"))
}
pub fn migration_message(report: MigrationReport) -> String {
    format!(
        "database schema migrated from version {} to {} ({} applied)\n",
        report.previous_version, report.current_version, report.applied
    )
}
pub fn config_path(cli: &Cli) -> Option<&Path> {
    cli.config_file.as_deref()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn parses_administrative_and_primary_resource_boundaries() {
        assert!(matches!(
            parse(&strings(&["serve"])),
            Ok(Invocation::Run(Cli {
                command: Command::Serve,
                ..
            }))
        ));
        let parsed = parse(&strings(&[
            "currency",
            "list",
            "--page-size=1000",
            "--after",
            "USD",
        ]));
        assert!(
            matches!(parsed, Ok(Invocation::Run(Cli { command: Command::CurrencyList { page_size: Some(1000), after: Some(after) }, .. })) if after == "USD")
        );
        let parsed = parse(&strings(&[
            "account", "create", "--id", "id", "--code", "1000", "--name", "Cash", "--kind",
            "asset",
        ]));
        assert!(matches!(
            parsed,
            Ok(Invocation::Run(Cli {
                command: Command::AccountCreate {
                    kind: AccountKind::Asset,
                    parent_id: None,
                    ..
                },
                ..
            }))
        ));
    }

    #[test]
    fn parses_repeated_postings_and_configuration_options() {
        let args = strings(&[
            "journal",
            "post",
            "--id",
            "journal",
            "--occurred-at",
            "2026-08-15",
            "--posting",
            "p1,a1,debit,USD,1",
            "--posting=p2,a2,credit,USD,1",
            "--database-path",
            "ledger.db",
        ]);
        let parsed = parse(&args);
        assert!(
            matches!(parsed, Ok(Invocation::Run(Cli { command: Command::JournalPost { occurred_at: (2026, 8, 15), postings, .. }, config_arguments, .. })) if postings.len() == 2 && config_arguments == strings(&["--database-path", "ledger.db"]))
        );
    }

    #[test]
    fn rejects_missing_duplicate_unknown_and_malformed_resource_input() {
        assert_eq!(parse(&[]), Err(ParseError::MissingCommand));
        assert_eq!(
            parse(&strings(&["currency", "create", "--code", "USD"])),
            Err(ParseError::MissingOption("name".into()))
        );
        assert_eq!(
            parse(&strings(&[
                "currency", "get", "--code", "USD", "--code", "EUR"
            ])),
            Err(ParseError::DuplicateOption("code".into()))
        );
        assert!(
            matches!(parse(&strings(&["account", "create", "--id", "x", "--code", "1", "--name", "x", "--kind", "other"])), Err(ParseError::InvalidOption { option, .. }) if option == "kind")
        );
        assert!(matches!(
            parse(&strings(&[
                "journal",
                "post",
                "--id",
                "x",
                "--occurred-at",
                "15-08-2026",
                "--posting",
                "bad"
            ])),
            Err(ParseError::InvalidOption { .. })
        ));
        assert!(matches!(
            parse(&strings(&[
                "currency", "get", "--code", "USD", "--bogus", "x"
            ])),
            Err(ParseError::UnexpectedArgument(_))
        ));
    }

    #[test]
    fn parses_lifecycle_operation_and_history_commands() {
        let period = parse(&strings(&[
            "period",
            "create",
            "--id",
            "p",
            "--start",
            "2026-01-01",
            "--end",
            "2026-12-31",
        ]));
        assert!(matches!(
            period,
            Ok(Invocation::Run(Cli {
                command: Command::PeriodCreate {
                    start: (2026, 1, 1),
                    end: (2026, 12, 31),
                    ..
                },
                ..
            }))
        ));
        let audit = parse(&strings(&[
            "audit",
            "list",
            "--page-size",
            "1000",
            "--after",
            "1,event",
        ]));
        assert!(
            matches!(audit, Ok(Invocation::Run(Cli { command: Command::AuditList { page_size: Some(1000), after: Some(value) }, .. })) if value == "1,event")
        );
        assert!(
            matches!(parse(&strings(&["balance", "trial", "--currency", "USD"])), Ok(Invocation::Run(Cli { command: Command::TrialBalance { currency_code }, .. })) if currency_code == "USD")
        );
    }

    #[test]
    fn rejects_invalid_lifecycle_command_syntax() {
        assert_eq!(
            parse(&strings(&["period", "close"])),
            Err(ParseError::MissingOption("id".into()))
        );
        assert!(
            matches!(parse(&strings(&["audit", "record", "--id", "x", "--recorded-at", "not-a-number", "--actor-id", "a", "--summary", "s"])), Err(ParseError::InvalidOption { option, .. }) if option == "recorded-at")
        );
        assert_eq!(
            parse(&strings(&["balance", "account", "--id", "a", "--id", "b"])),
            Err(ParseError::DuplicateOption("id".into()))
        );
    }

    #[test]
    fn parses_output_mode_and_enforces_standard_input_boundary() {
        let parsed = parse(&strings(&[
            "currency",
            "get",
            "--code",
            "USD",
            "--output=json",
        ]));
        assert!(matches!(
            parsed,
            Ok(Invocation::Run(Cli {
                output_format: OutputFormat::Json,
                ..
            }))
        ));
        assert_eq!(
            parse(&strings(&[
                "currency", "get", "--code", "USD", "--output", "human", "--output", "json"
            ])),
            Err(ParseError::DuplicateOption("output".into()))
        );
        assert!(matches!(
            parse(&strings(&[
                "currency", "get", "--code", "USD", "--output", "xml"
            ])),
            Err(ParseError::InvalidOption { option, .. }) if option == "output"
        ));

        let args = strings(&[
            "journal",
            "post",
            "--id",
            "journal",
            "--occurred-at",
            "2026-08-15",
            "--posting=-",
        ]);
        let exact = vec![b'x'; MAX_STANDARD_INPUT_BYTES];
        let expanded =
            expand_standard_input(&args, exact.as_slice()).expect("exact limit is valid");
        assert_eq!(
            expanded.last().map(String::len),
            Some(MAX_STANDARD_INPUT_BYTES)
        );
        let excessive = vec![b'x'; MAX_STANDARD_INPUT_BYTES + 1];
        assert!(matches!(
            expand_standard_input(&args, excessive.as_slice()),
            Err(AdminError::StandardInput(message)) if message.contains("byte limit")
        ));
    }
}
