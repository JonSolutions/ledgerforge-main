//! Versioned HTTP server foundation for LedgerForge.
//!
//! [`HttpApi`] owns the adapter-wide invariants shared by every endpoint:
//! routes live below `/v1`, request bodies are bounded by the validated
//! configuration value, and every response carries a validated or generated
//! `X-Request-Id`. Public failures use [`ErrorEnvelope`], whose stable code,
//! safe message, structured details, and request id never contain a service
//! error's internal display text. Primary currency, account, and immediately
//! posted journal transaction routes compose the typed service layer. Lifecycle,
//! balance operations, and bounded history routes use that same boundary.
//! Liveness, dependency-aware readiness, bounded Prometheus metrics,
//! fail-fast concurrency admission, and configured graceful shutdown complete
//! the HTTP operational contract. Every request emits one structured
//! `tracing` event (`request_id`, `method`, `path`, `status`, `duration_ms`)
//! at a severity chosen from its final status class; request bodies, query
//! strings, and headers other than the validated request id are never
//! logged. A handler panic is caught before it reaches a client, logged as a
//! fixed-message `tracing` error carrying only the request id (never the raw
//! panic payload), and answered with the same safe `internal_error`
//! envelope as any other unavailable-storage failure.

use std::collections::BTreeMap;
use std::fmt;
use std::future::{Future, IntoFuture};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use configuration::{Config, RequestBodyLimit, ShutdownTimeout};
use domain::{
    AccountCode, AccountKind, AuditEventId, CalendarDate, CurrencyCode, DebitOrCredit,
    JournalTransactionId, Timestamp,
};
use serde::{Deserialize, Serialize};
use service::{
    AccountCursor, AuditEventCursor, CurrencyCursor, JournalHistoryCursor, LedgerService, Page,
    PostingInput, RepositoryError, ServiceError,
};
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};
use tower_http::limit::RequestBodyLimitLayer;

/// Header used to receive and return the stable request correlation id.
pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");
/// Inclusive maximum length of a caller-supplied request identifier.
pub const MAX_REQUEST_ID_BYTES: usize = 128;

/// A validated, log-safe request correlation identifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestId(String);

impl RequestId {
    /// Validates a caller-supplied request identifier.
    ///
    /// Values must contain 1..=128 visible ASCII bytes. This prevents control
    /// characters, Unicode ambiguity, and unbounded log or response data.
    pub fn parse(value: &str) -> Result<Self, RequestIdError> {
        let len = value.len();
        if len == 0 || len > MAX_REQUEST_ID_BYTES {
            return Err(RequestIdError::InvalidLength { actual: len });
        }
        if !value.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
            return Err(RequestIdError::InvalidCharacters);
        }
        Ok(Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Typed validation failure for a public request identifier.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum RequestIdError {
    #[error(
        "request id length must be between 1 and {MAX_REQUEST_ID_BYTES} bytes (received {actual})"
    )]
    InvalidLength { actual: usize },
    #[error("request id must contain visible ASCII characters only")]
    InvalidCharacters,
}

/// Stable public JSON error representation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

/// The error fields nested below `error` in every failure response.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ErrorBody {
    pub code: &'static str,
    pub message: &'static str,
    pub details: BTreeMap<String, String>,
    pub request_id: String,
}

/// A classified HTTP failure that can be rendered without implementation details.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpError {
    status: StatusCode,
    code: &'static str,
    message: &'static str,
    details: BTreeMap<String, String>,
}

impl HttpError {
    #[must_use]
    pub fn new(status: StatusCode, code: &'static str, message: &'static str) -> Self {
        Self {
            status,
            code,
            message,
            details: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn status(&self) -> StatusCode {
        self.status
    }

    #[must_use]
    pub fn envelope(&self, request_id: &RequestId) -> ErrorEnvelope {
        ErrorEnvelope {
            error: ErrorBody {
                code: self.code,
                message: self.message,
                details: self.details.clone(),
                request_id: request_id.as_str().to_owned(),
            },
        }
    }

    #[must_use]
    pub fn into_response(self, request_id: &RequestId) -> Response {
        (self.status, Json(self.envelope(request_id))).into_response()
    }
}

impl From<ServiceError> for HttpError {
    fn from(error: ServiceError) -> Self {
        if let ServiceError::Repository(repository) = error {
            return repository.into();
        }
        Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "the request contains invalid ledger data",
        )
    }
}

impl From<RepositoryError> for HttpError {
    fn from(error: RepositoryError) -> Self {
        match error {
            RepositoryError::NotFound => Self::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "the requested ledger resource was not found",
            ),
            RepositoryError::Conflict
            | RepositoryError::AlreadyClaimed
            | RepositoryError::ClaimNotOwned => Self::new(
                StatusCode::CONFLICT,
                "conflict",
                "the request conflicts with the current ledger state",
            ),
            RepositoryError::MissingReference | RepositoryError::AccountHierarchyCycle => {
                Self::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_relationship",
                    "the requested ledger relationship is invalid",
                )
            }
            RepositoryError::TooManyPostings { .. } | RepositoryError::InvalidPageSize { .. } => {
                Self::new(
                    StatusCode::BAD_REQUEST,
                    "limit_exceeded",
                    "the request exceeds a ledger limit",
                )
            }
            RepositoryError::BalanceOverflow => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "balance_overflow",
                "the requested balance cannot be represented",
            ),
            RepositoryError::ReadFailed
            | RepositoryError::WriteFailed
            | RepositoryError::InvalidStoredData => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "the ledger service could not complete the request",
            ),
        }
    }
}

#[derive(Debug)]
struct ApiState {
    next_request_id: AtomicU64,
    service: LedgerService,
    concurrency: Arc<Semaphore>,
    concurrency_limit: usize,
    metrics: Metrics,
}

#[derive(Debug)]
struct Metrics {
    requests_total: AtomicU64,
    rejected_total: AtomicU64,
    responses: [AtomicU64; 5],
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            requests_total: AtomicU64::new(0),
            rejected_total: AtomicU64::new(0),
            responses: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

/// Reusable router builder with validated server configuration.
#[derive(Clone, Debug)]
pub struct HttpApi {
    listen_addr: SocketAddr,
    request_body_limit: RequestBodyLimit,
    shutdown_timeout: ShutdownTimeout,
    state: Arc<ApiState>,
}

impl HttpApi {
    /// Builds the HTTP adapter from an already validated application config.
    #[must_use]
    pub fn new(config: &Config, service: LedgerService) -> Self {
        Self {
            listen_addr: config.http.listen_addr,
            request_body_limit: config.http.request_body_limit,
            shutdown_timeout: config.runtime.shutdown_timeout,
            state: Arc::new(ApiState {
                next_request_id: AtomicU64::new(1),
                service,
                concurrency: Arc::new(Semaphore::new(config.runtime.max_concurrent_requests.get())),
                concurrency_limit: config.runtime.max_concurrent_requests.get(),
                metrics: Metrics::default(),
            }),
        }
    }

    /// Builds the versioned primary-resource router.
    pub fn router(&self) -> Router {
        Router::new()
            .route("/health", get(health))
            .route("/ready", get(readiness))
            .route("/metrics", get(metrics))
            .route("/v1", get(api_root))
            .route("/v1/currencies", post(create_currency).get(list_currencies))
            .route("/v1/currencies/{code}", get(get_currency))
            .route("/v1/accounts", post(create_account).get(list_accounts))
            .route("/v1/accounts/{id}", get(get_account))
            .route("/v1/journal-transactions", post(post_journal_transaction))
            .route("/v1/journal-transactions/drafts", post(create_draft))
            .route("/v1/journal-transactions/history", get(journal_history))
            .route(
                "/v1/journal-transactions/{id}",
                get(get_journal_transaction),
            )
            .route("/v1/journal-transactions/{id}/post", post(post_draft))
            .route("/v1/journal-transactions/{id}/void", post(void_journal))
            .route("/v1/accounting-periods", post(create_accounting_period))
            .route("/v1/accounting-periods/{id}", get(get_accounting_period))
            .route("/v1/accounting-periods/{id}/close", post(close_period))
            .route("/v1/accounting-periods/{id}/reopen", post(reopen_period))
            .route("/v1/reconciliations", post(create_reconciliation))
            .route("/v1/reconciliations/{id}", get(get_reconciliation))
            .route(
                "/v1/reconciliations/{id}/compare",
                post(compare_reconciliation),
            )
            .route(
                "/v1/audit-events",
                post(record_audit_event).get(list_audit_events),
            )
            .route("/v1/audit-events/{id}", get(get_audit_event))
            .route("/v1/accounts/{id}/balances", get(account_balance))
            .route("/v1/trial-balances/{code}", get(trial_balance))
            .fallback(not_found)
            .layer(RequestBodyLimitLayer::new(self.request_body_limit.get()))
            .layer(middleware::from_fn(catch_panic))
            .layer(middleware::from_fn_with_state(
                Arc::clone(&self.state),
                concurrency_limit,
            ))
            .layer(middleware::from_fn_with_state(
                Arc::clone(&self.state),
                request_context,
            ))
            .with_state(Arc::clone(&self.state))
    }

    /// Binds the configured listener without exposing address details on failure.
    pub async fn bind(&self) -> Result<TcpListener, ServerError> {
        TcpListener::bind(self.listen_addr)
            .await
            .map_err(|_| ServerError::BindFailed)
    }

    /// Serves the foundation router on a caller-owned listener.
    pub async fn serve(&self, listener: TcpListener) -> Result<(), ServerError> {
        axum::serve(listener, self.router())
            .await
            .map_err(|_| ServerError::ServeFailed)
    }

    /// Serves until the supplied shutdown signal resolves, then allows
    /// in-flight requests up to the configured shutdown timeout.
    pub async fn serve_with_shutdown<F>(
        &self,
        listener: TcpListener,
        shutdown: F,
    ) -> Result<(), ServerError>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (signal_sent, signal_received) = tokio::sync::oneshot::channel();
        let observed_shutdown = async move {
            shutdown.await;
            let _result = signal_sent.send(());
        };
        let server = axum::serve(listener, self.router())
            .with_graceful_shutdown(observed_shutdown)
            .into_future();
        await_server_shutdown(server, signal_received, self.shutdown_timeout.get()).await
    }

    /// Reserves one configured request slot, primarily for deterministic
    /// admission-boundary verification by transport integrators.
    pub fn try_acquire_request_permit(&self) -> Result<RequestPermit, AdmissionError> {
        self.state
            .concurrency
            .clone()
            .try_acquire_owned()
            .map(RequestPermit)
            .map_err(classify_admission_error)
    }
}

async fn await_server_shutdown<F, E>(
    server: F,
    signal_received: tokio::sync::oneshot::Receiver<()>,
    timeout: Duration,
) -> Result<(), ServerError>
where
    F: Future<Output = Result<(), E>>,
{
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => result.map_err(|_| ServerError::ServeFailed),
        _result = signal_received => tokio::time::timeout(timeout, &mut server)
            .await
            .map_err(|_| ServerError::ShutdownTimedOut)?
            .map_err(|_| ServerError::ServeFailed),
    }
}

/// Scoped ownership of one admitted HTTP request slot.
#[derive(Debug)]
pub struct RequestPermit(#[allow(dead_code)] OwnedSemaphorePermit);

/// Typed concurrency admission failure.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum AdmissionError {
    #[error("the HTTP server is at its concurrent request limit")]
    AtCapacity,
    #[error("the HTTP server is unavailable")]
    Closed,
}

fn classify_admission_error(error: TryAcquireError) -> AdmissionError {
    match error {
        TryAcquireError::NoPermits => AdmissionError::AtCapacity,
        TryAcquireError::Closed => AdmissionError::Closed,
    }
}

/// Sanitized startup/runtime server failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ServerError {
    #[error("could not bind the HTTP listener")]
    BindFailed,
    #[error("the HTTP server stopped unexpectedly")]
    ServeFailed,
    #[error("the HTTP server did not drain before the shutdown timeout")]
    ShutdownTimedOut,
}

#[derive(Serialize)]
struct ProbeStatus {
    status: &'static str,
}

async fn health() -> Json<ProbeStatus> {
    Json(ProbeStatus { status: "ok" })
}

async fn readiness(State(state): State<Arc<ApiState>>) -> Response {
    match state.service.repository().readiness_check() {
        Ok(()) => Json(ProbeStatus { status: "ready" }).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ProbeStatus {
                status: "not_ready",
            }),
        )
            .into_response(),
    }
}

async fn metrics(State(state): State<Arc<ApiState>>) -> Response {
    let body = render_metrics(&state);
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4",
        )],
        body,
    )
        .into_response()
}

fn render_metrics(state: &ApiState) -> String {
    let mut output = format!(
        "# TYPE ledgerforge_http_requests_total counter\nledgerforge_http_requests_total {}\n# TYPE ledgerforge_http_requests_rejected_total counter\nledgerforge_http_requests_rejected_total {}\n# TYPE ledgerforge_http_requests_in_flight gauge\nledgerforge_http_requests_in_flight {}\n",
        state.metrics.requests_total.load(Ordering::Relaxed),
        state.metrics.rejected_total.load(Ordering::Relaxed),
        state
            .concurrency_limit
            .saturating_sub(state.concurrency.available_permits())
    );
    for (index, class) in ["1xx", "2xx", "3xx", "4xx", "5xx"].iter().enumerate() {
        output.push_str(&format!(
            "ledgerforge_http_responses_total{{status_class=\"{class}\"}} {}\n",
            state.metrics.responses[index].load(Ordering::Relaxed)
        ));
    }
    output
}

#[derive(Serialize)]
struct ApiRoot {
    name: &'static str,
    version: &'static str,
}

async fn api_root() -> Json<ApiRoot> {
    Json(ApiRoot {
        name: "LedgerForge",
        version: "v1",
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateCurrency {
    code: String,
    name: String,
    minor_unit_scale: u8,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateAccount {
    id: String,
    code: String,
    name: String,
    kind: AccountKind,
    parent_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateJournalTransaction {
    id: String,
    postings: Vec<CreatePosting>,
    occurred_at: CreateDate,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreatePosting {
    id: String,
    account_id: String,
    direction: DebitOrCredit,
    currency_code: String,
    minor_units: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateDate {
    year: i32,
    month: u8,
    day: u8,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    page_size: usize,
    after: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateAccountingPeriod {
    id: String,
    start: CreateDate,
    end: CreateDate,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateReconciliation {
    id: String,
    account_id: String,
    currency_code: String,
    statement_minor_units: i64,
    as_of: CreateDate,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareReconciliation {
    currency_code: String,
    minor_units: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordAuditEvent {
    id: String,
    recorded_at_unix_seconds: u64,
    actor_id: String,
    summary: String,
}

#[derive(Debug, Serialize)]
struct PageResponse<T> {
    items: Vec<T>,
    next_cursor: Option<String>,
}

async fn create_currency(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    payload: Result<Json<CreateCurrency>, JsonRejection>,
) -> Response {
    let payload = match json_payload(payload, &request_id) {
        Ok(payload) => payload,
        Err(error) => return error.into_response(&request_id),
    };
    match state
        .service
        .create_currency(&payload.code, &payload.name, payload.minor_unit_scale)
    {
        Ok(currency) => (StatusCode::CREATED, Json(currency)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn get_currency(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(code): Path<String>,
) -> Response {
    service_response(state.service.get_currency(&code), &request_id)
}

async fn list_currencies(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Response {
    let query = match query_payload(query, &request_id) {
        Ok(query) => query,
        Err(error) => return error.into_response(&request_id),
    };
    let after = match query.after.as_deref().map(CurrencyCode::parse).transpose() {
        Ok(after) => after.map(CurrencyCursor::new),
        Err(error) => return HttpError::from(ServiceError::from(error)).into_response(&request_id),
    };
    match state.service.list_currencies(query.page_size, after) {
        Ok(page) => Json(currency_page(page)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn create_account(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    payload: Result<Json<CreateAccount>, JsonRejection>,
) -> Response {
    let payload = match json_payload(payload, &request_id) {
        Ok(payload) => payload,
        Err(error) => return error.into_response(&request_id),
    };
    match state.service.create_account(
        &payload.id,
        &payload.code,
        &payload.name,
        payload.kind,
        payload.parent_id.as_deref(),
    ) {
        Ok(account) => (StatusCode::CREATED, Json(account)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn get_account(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.get_account(&id), &request_id)
}

async fn list_accounts(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Response {
    let query = match query_payload(query, &request_id) {
        Ok(query) => query,
        Err(error) => return error.into_response(&request_id),
    };
    let after = match query.after.map(AccountCode::parse).transpose() {
        Ok(after) => after.map(AccountCursor::new),
        Err(error) => return HttpError::from(ServiceError::from(error)).into_response(&request_id),
    };
    match state.service.list_accounts(query.page_size, after) {
        Ok(page) => Json(account_page(page)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn post_journal_transaction(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    payload: Result<Json<CreateJournalTransaction>, JsonRejection>,
) -> Response {
    let payload = match json_payload(payload, &request_id) {
        Ok(payload) => payload,
        Err(error) => return error.into_response(&request_id),
    };
    let postings = payload
        .postings
        .into_iter()
        .map(|posting| PostingInput {
            id: posting.id,
            account_id: posting.account_id,
            direction: posting.direction,
            currency_code: posting.currency_code,
            minor_units: posting.minor_units,
        })
        .collect();
    match state.service.post_journal_transaction(
        &payload.id,
        postings,
        payload.occurred_at.year,
        payload.occurred_at.month,
        payload.occurred_at.day,
    ) {
        Ok(journal) => (StatusCode::CREATED, Json(journal)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

fn postings(payload: CreateJournalTransaction) -> (String, Vec<PostingInput>, CreateDate) {
    let values = payload
        .postings
        .into_iter()
        .map(|posting| PostingInput {
            id: posting.id,
            account_id: posting.account_id,
            direction: posting.direction,
            currency_code: posting.currency_code,
            minor_units: posting.minor_units,
        })
        .collect();
    (payload.id, values, payload.occurred_at)
}

async fn create_draft(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    payload: Result<Json<CreateJournalTransaction>, JsonRejection>,
) -> Response {
    let payload = match json_payload(payload, &request_id) {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    let (id, postings, date) = postings(payload);
    match state
        .service
        .create_draft_journal_transaction(&id, postings, date.year, date.month, date.day)
    {
        Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn post_draft(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(
        state.service.post_draft_journal_transaction(&id),
        &request_id,
    )
}

async fn void_journal(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.void_journal_transaction(&id), &request_id)
}

async fn create_accounting_period(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    payload: Result<Json<CreateAccountingPeriod>, JsonRejection>,
) -> Response {
    let value = match json_payload(payload, &request_id) {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    match state.service.create_accounting_period(
        &value.id,
        value.start.year,
        value.start.month,
        value.start.day,
        value.end.year,
        value.end.month,
        value.end.day,
    ) {
        Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn get_accounting_period(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.get_accounting_period(&id), &request_id)
}
async fn close_period(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.close_accounting_period(&id), &request_id)
}
async fn reopen_period(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.reopen_accounting_period(&id), &request_id)
}

async fn create_reconciliation(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    payload: Result<Json<CreateReconciliation>, JsonRejection>,
) -> Response {
    let value = match json_payload(payload, &request_id) {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    match state.service.create_reconciliation(
        &value.id,
        &value.account_id,
        &value.currency_code,
        value.statement_minor_units,
        value.as_of.year,
        value.as_of.month,
        value.as_of.day,
    ) {
        Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}
async fn get_reconciliation(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.get_reconciliation(&id), &request_id)
}
async fn compare_reconciliation(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
    payload: Result<Json<CompareReconciliation>, JsonRejection>,
) -> Response {
    let value = match json_payload(payload, &request_id) {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    service_response(
        state
            .service
            .compare_reconciliation(&id, &value.currency_code, value.minor_units),
        &request_id,
    )
}

async fn record_audit_event(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    payload: Result<Json<RecordAuditEvent>, JsonRejection>,
) -> Response {
    let value = match json_payload(payload, &request_id) {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    match state.service.record_audit_event(
        &value.id,
        value.recorded_at_unix_seconds,
        &value.actor_id,
        &value.summary,
    ) {
        Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}
async fn get_audit_event(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.get_audit_event(&id), &request_id)
}

async fn list_audit_events(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Response {
    let query = match query_payload(query, &request_id) {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    let after = match query.after.as_deref().map(parse_audit_cursor).transpose() {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    match state.service.list_audit_events(query.page_size, after) {
        Ok(page) => Json(audit_page(page)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn journal_history(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Response {
    let query = match query_payload(query, &request_id) {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    let after = match query.after.as_deref().map(parse_journal_cursor).transpose() {
        Ok(value) => value,
        Err(error) => return error.into_response(&request_id),
    };
    match state.service.list_journal_history(query.page_size, after) {
        Ok(page) => Json(journal_page(page)).into_response(),
        Err(error) => HttpError::from(error).into_response(&request_id),
    }
}

async fn account_balance(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.account_balance(&id), &request_id)
}
async fn trial_balance(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(code): Path<String>,
) -> Response {
    service_response(state.service.trial_balance(&code), &request_id)
}

async fn get_journal_transaction(
    State(state): State<Arc<ApiState>>,
    axum::Extension(request_id): axum::Extension<RequestId>,
    Path(id): Path<String>,
) -> Response {
    service_response(state.service.get_journal_transaction(&id), &request_id)
}

fn service_response<T: Serialize>(
    result: Result<T, ServiceError>,
    request_id: &RequestId,
) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => HttpError::from(error).into_response(request_id),
    }
}

fn json_payload<T>(
    payload: Result<Json<T>, JsonRejection>,
    _request_id: &RequestId,
) -> Result<T, HttpError> {
    payload.map(|Json(value)| value).map_err(|_| {
        HttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "the request body must be valid JSON matching the endpoint schema",
        )
    })
}

fn query_payload<T>(
    query: Result<Query<T>, QueryRejection>,
    _request_id: &RequestId,
) -> Result<T, HttpError> {
    query.map(|Query(value)| value).map_err(|_| {
        HttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_query",
            "the query parameters are invalid",
        )
    })
}

fn currency_page<T>(page: Page<T, CurrencyCursor>) -> PageResponse<T> {
    PageResponse {
        items: page.items,
        next_cursor: page
            .next_cursor
            .map(|cursor| cursor.code().as_str().to_owned()),
    }
}

fn account_page<T>(page: Page<T, AccountCursor>) -> PageResponse<T> {
    PageResponse {
        items: page.items,
        next_cursor: page
            .next_cursor
            .map(|cursor| cursor.code().as_str().to_owned()),
    }
}

fn invalid_cursor() -> HttpError {
    HttpError::new(
        StatusCode::BAD_REQUEST,
        "invalid_cursor",
        "the history cursor is invalid",
    )
}

fn parse_audit_cursor(value: &str) -> Result<AuditEventCursor, HttpError> {
    let (seconds, id) = value.split_once(',').ok_or_else(invalid_cursor)?;
    let seconds = seconds.parse::<u64>().map_err(|_| invalid_cursor())?;
    let recorded_at = Timestamp::from_unix_seconds(seconds).map_err(|_| invalid_cursor())?;
    let id = AuditEventId::parse(id).map_err(|_| invalid_cursor())?;
    Ok(AuditEventCursor::new(recorded_at, id))
}

fn parse_journal_cursor(value: &str) -> Result<JournalHistoryCursor, HttpError> {
    let (date, id) = value.split_once(',').ok_or_else(invalid_cursor)?;
    let mut parts = date.split('-');
    let year = parts
        .next()
        .and_then(|part| part.parse::<i32>().ok())
        .ok_or_else(invalid_cursor)?;
    let month = parts
        .next()
        .and_then(|part| part.parse::<u8>().ok())
        .ok_or_else(invalid_cursor)?;
    let day = parts
        .next()
        .and_then(|part| part.parse::<u8>().ok())
        .ok_or_else(invalid_cursor)?;
    if parts.next().is_some() {
        return Err(invalid_cursor());
    }
    let occurred_at = CalendarDate::new(year, month, day).map_err(|_| invalid_cursor())?;
    let id = JournalTransactionId::parse(id).map_err(|_| invalid_cursor())?;
    Ok(JournalHistoryCursor::new(occurred_at, id))
}

fn audit_page<T>(page: Page<T, AuditEventCursor>) -> PageResponse<T> {
    PageResponse {
        items: page.items,
        next_cursor: page.next_cursor.map(|cursor| {
            format!(
                "{},{}",
                cursor.recorded_at().unix_seconds(),
                cursor.id().as_uuid()
            )
        }),
    }
}

fn journal_page<T>(page: Page<T, JournalHistoryCursor>) -> PageResponse<T> {
    PageResponse {
        items: page.items,
        next_cursor: page.next_cursor.map(|cursor| {
            let date = cursor.occurred_at();
            format!(
                "{:04}-{:02}-{:02},{}",
                date.year(),
                date.month(),
                date.day(),
                cursor.id().as_uuid()
            )
        }),
    }
}

async fn not_found(axum::Extension(request_id): axum::Extension<RequestId>) -> Response {
    HttpError::new(
        StatusCode::NOT_FOUND,
        "route_not_found",
        "the requested API route was not found",
    )
    .into_response(&request_id)
}

async fn request_context(
    State(state): State<Arc<ApiState>>,
    mut request: Request,
    next: Next,
) -> Response {
    let request_id = match request.headers().get(&REQUEST_ID_HEADER) {
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|value| RequestId::parse(value).ok()),
        None => Some(generated_request_id(
            state.next_request_id.fetch_add(1, Ordering::Relaxed),
        )),
    };

    let Some(request_id) = request_id else {
        let generated = generated_request_id(state.next_request_id.fetch_add(1, Ordering::Relaxed));
        return response_with_request_id(
            HttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request_id",
                "X-Request-Id must contain 1 to 128 visible ASCII characters",
            )
            .into_response(&generated),
            &generated,
        );
    };

    request.extensions_mut().insert(request_id.clone());
    state.metrics.requests_total.fetch_add(1, Ordering::Relaxed);
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let started_at = Instant::now();
    let mut response = next.run(request).await;
    if response.status() == StatusCode::PAYLOAD_TOO_LARGE {
        response = HttpError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request_body_too_large",
            "the request body exceeds the configured limit",
        )
        .into_response(&request_id);
    }
    let class = usize::from(response.status().as_u16() / 100);
    if let Some(counter) = class
        .checked_sub(1)
        .and_then(|index| state.metrics.responses.get(index))
    {
        counter.fetch_add(1, Ordering::Relaxed);
    }
    let duration_ms = u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
    record_request_event(&request_id, &method, &path, response.status(), duration_ms);
    response_with_request_id(response, &request_id)
}

/// Emits one structured tracing event per request at a severity chosen from
/// the final response status. Only the validated request id, method, path,
/// status, and duration are recorded: request bodies, query strings, and
/// other headers are never included, so caller-supplied data cannot leak
/// into operational logs.
fn record_request_event(
    request_id: &RequestId,
    method: &Method,
    path: &str,
    status: StatusCode,
    duration_ms: u64,
) {
    let status = u64::from(status.as_u16());
    if status >= 500 {
        tracing::error!(
            request_id = %request_id.as_str(),
            method = %method,
            path,
            status,
            duration_ms,
            "http_request_completed"
        );
    } else if status >= 400 {
        tracing::warn!(
            request_id = %request_id.as_str(),
            method = %method,
            path,
            status,
            duration_ms,
            "http_request_completed"
        );
    } else {
        tracing::info!(
            request_id = %request_id.as_str(),
            method = %method,
            path,
            status,
            duration_ms,
            "http_request_completed"
        );
    }
}

/// Catches a panicking handler before it can crash the connection or leak
/// its payload to a caller. The panic is logged internally with only a
/// fixed message and the correlated request id (never the raw panic
/// payload, which could carry unsanitized dynamic content), and the caller
/// receives the same safe `internal_error` envelope as any other
/// unavailable-storage failure.
async fn catch_panic(request: Request, next: Next) -> Response {
    let request_id = request.extensions().get::<RequestId>().cloned();
    match run_catching_panics(next.run(request)).await {
        Ok(response) => response,
        Err(()) => {
            let request_id = request_id.unwrap_or_else(|| generated_request_id(0));
            tracing::error!(
                request_id = %request_id.as_str(),
                "request handler panicked"
            );
            HttpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "the ledger service could not complete the request",
            )
            .into_response(&request_id)
        }
    }
}

/// Runs `future` on an isolated task so a panic inside it becomes a typed
/// failure instead of unwinding through this middleware.
async fn run_catching_panics<F>(future: F) -> Result<Response, ()>
where
    F: Future<Output = Response> + Send + 'static,
{
    tokio::spawn(future).await.map_err(|_| ())
}

async fn concurrency_limit(
    State(state): State<Arc<ApiState>>,
    request: Request,
    next: Next,
) -> Response {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .cloned()
        .unwrap_or_else(|| generated_request_id(0));
    let permit = match state.concurrency.clone().try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            state.metrics.rejected_total.fetch_add(1, Ordering::Relaxed);
            return HttpError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "concurrency_limit_exceeded",
                "the server is at its concurrent request limit",
            )
            .into_response(&request_id);
        }
    };
    let response = next.run(request).await;
    drop(permit);
    response
}

fn generated_request_id(sequence: u64) -> RequestId {
    RequestId(format!("lf-{sequence:016x}"))
}

fn response_with_request_id(mut response: Response, request_id: &RequestId) -> Response {
    if let Ok(value) = HeaderValue::from_str(request_id.as_str()) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    response
}

impl fmt::Display for HttpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for HttpError {}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::future::{pending, ready};

    use axum::body::{Body, to_bytes};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn server_completion_before_shutdown_is_successful() {
        let (_sender, receiver) = tokio::sync::oneshot::channel();
        assert_eq!(
            await_server_shutdown(ready(Ok::<(), ()>(())), receiver, Duration::from_secs(1)).await,
            Ok(())
        );
    }

    #[tokio::test]
    async fn graceful_shutdown_accepts_completion_within_the_boundary() {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        assert!(sender.send(()).is_ok());
        assert_eq!(
            await_server_shutdown(ready(Ok::<(), ()>(())), receiver, Duration::from_secs(1)).await,
            Ok(())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn graceful_shutdown_timeout_is_typed_and_sanitized() {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        assert!(sender.send(()).is_ok());
        let result = await_server_shutdown(
            pending::<Result<(), ()>>(),
            receiver,
            Duration::from_millis(1),
        )
        .await;
        assert_eq!(result, Err(ServerError::ShutdownTimedOut));
        let error = ServerError::ShutdownTimedOut;
        assert_eq!(
            error.to_string(),
            "the HTTP server did not drain before the shutdown timeout"
        );
    }

    #[tokio::test]
    async fn run_catching_panics_isolates_a_panicking_future_without_propagating_it() {
        let succeeded = run_catching_panics(ready(StatusCode::OK.into_response())).await;
        assert!(succeeded.is_ok());

        async fn always_panics() -> Response {
            panic!("boom");
        }
        let caught = run_catching_panics(always_panics()).await;
        assert!(caught.is_err());
    }

    #[tokio::test]
    async fn a_panicking_handler_is_contained_and_the_router_keeps_serving() {
        async fn panicking_handler() -> Response {
            panic!("boom: sensitive detail that must never reach a caller");
        }
        async fn ok_handler() -> Response {
            StatusCode::OK.into_response()
        }

        let router = Router::new()
            .route("/panic", get(panicking_handler))
            .route("/ok", get(ok_handler))
            .layer(middleware::from_fn(catch_panic));

        let panicked = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/panic")
                    .extension(RequestId::parse("contained-panic").unwrap())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // The X-Request-Id response header is attached by the outer
        // `request_context` layer in the real router; this minimal router
        // only exercises `catch_panic`, so correlation is verified through
        // the envelope body's `request_id` field instead.
        assert_eq!(panicked.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(panicked.into_body(), 16 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(body["error"]["code"], "internal_error");
        assert_eq!(body["error"]["request_id"], "contained-panic");
        let body_text = body.to_string();
        assert!(!body_text.contains("boom"));
        assert!(!body_text.contains("sensitive detail"));
        assert!(!body_text.contains("panicked"));

        let healthy = router
            .oneshot(Request::builder().uri("/ok").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(healthy.status(), StatusCode::OK);
    }
}
