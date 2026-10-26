#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use configuration::{ConcurrencyLimit, Config, DatabasePath, RequestBodyLimit};
use http_api::{
    AdmissionError, HttpApi, HttpError, MAX_REQUEST_ID_BYTES, REQUEST_ID_HEADER, RequestId,
    RequestIdError, ServerError,
};
use persistence::{ConnectionManager, LedgerRepository};
use serde_json::{Value, json};
use service::{LedgerService, RepositoryError, ServiceError};
use tempfile::TempDir;
use tower::ServiceExt;

// `tracing`'s per-callsite "interest" cache is a single global optimization:
// once any thread evaluates a given `tracing::info!`/`warn!`/`error!` site
// under the default no-op subscriber, that site can stay cached as
// uninteresting for the rest of the process. Installing a fresh subscriber
// per test with `tracing::subscriber::set_default` does not rebuild that
// cache, so in a parallel test binary where many other tests already
// exercise the same tracing call sites, events can go silently missing.
// Installing exactly one real global subscriber for the whole process
// (guarded by `Once`, so every callsite is registered against it from the
// start) and routing each event by thread through a thread-local buffer
// avoids the race entirely: there is only ever one subscriber to evaluate
// interest against, and per-test isolation happens in the writer, not in
// the dispatcher.
thread_local! {
    static TRACING_CAPTURE: std::cell::RefCell<Option<Arc<Mutex<Vec<u8>>>>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Clone, Copy)]
struct ThreadLocalCaptureWriter;

impl std::io::Write for ThreadLocalCaptureWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        TRACING_CAPTURE.with(|cell| {
            if let Some(buffer) = cell.borrow().as_ref() {
                buffer.lock().unwrap().extend_from_slice(buf);
            }
        });
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Scoped ownership of this thread's captured tracing output; clears the
/// thread-local buffer on drop so later tests on a reused thread never see
/// a prior test's log lines.
struct TracingCaptureGuard;

impl Drop for TracingCaptureGuard {
    fn drop(&mut self) {
        TRACING_CAPTURE.with(|cell| *cell.borrow_mut() = None);
    }
}

/// Installs the process-wide capturable tracing subscriber (once) and
/// starts capturing this thread's tracing output into a fresh buffer.
fn begin_tracing_capture() -> (Arc<Mutex<Vec<u8>>>, TracingCaptureGuard) {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(|| ThreadLocalCaptureWriter)
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
    let buffer = Arc::new(Mutex::new(Vec::new()));
    TRACING_CAPTURE.with(|cell| *cell.borrow_mut() = Some(Arc::clone(&buffer)));
    (buffer, TracingCaptureGuard)
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), 16 * 1024)
        .await
        .expect("bounded response body");
    serde_json::from_slice(&bytes).expect("response is JSON")
}

async fn response_text(response: axum::response::Response) -> String {
    let bytes = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("bounded response body");
    String::from_utf8(bytes.to_vec()).expect("response is UTF-8")
}

fn api(config: &Config) -> (TempDir, HttpApi) {
    let directory = TempDir::new().unwrap();
    let path = DatabasePath::new(directory.path().join("ledger.sqlite3")).unwrap();
    let manager = ConnectionManager::new(&path);
    manager.migrate().unwrap();
    let service = LedgerService::new(LedgerRepository::new(manager));
    (directory, HttpApi::new(config, service))
}

#[tokio::test]
async fn version_root_returns_success_and_propagates_request_id() {
    let (_directory, api) = api(&Config::default());
    let response = api
        .router()
        .oneshot(
            Request::builder()
                .uri("/v1")
                .header(REQUEST_ID_HEADER, "caller-42")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[&REQUEST_ID_HEADER], "caller-42");
    assert_eq!(
        response_json(response).await,
        json!({"name":"LedgerForge","version":"v1"})
    );
}

#[tokio::test]
async fn operational_probes_and_metrics_are_observable_and_bounded() {
    let (_directory, api) = api(&Config::default());
    let router = api.router();

    let health = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(response_json(health).await, json!({"status":"ok"}));

    let ready = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ready.status(), StatusCode::OK);
    assert_eq!(response_json(ready).await, json!({"status":"ready"}));

    let metrics = router
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .header(REQUEST_ID_HEADER, "must-not-be-a-label")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(metrics.status(), StatusCode::OK);
    assert_eq!(
        metrics.headers()["content-type"],
        "text/plain; version=0.0.4"
    );
    let body = response_text(metrics).await;
    assert!(body.contains("ledgerforge_http_requests_total 3"));
    assert!(body.contains("status_class=\"2xx\""));
    assert!(body.contains("ledgerforge_http_requests_in_flight 1"));
    assert!(!body.contains("must-not-be-a-label"));
    assert!(!body.contains("request_id"));
}

#[tokio::test]
async fn readiness_fails_safely_when_storage_is_unavailable() {
    let (directory, api) = api(&Config::default());
    std::fs::remove_file(directory.path().join("ledger.sqlite3")).unwrap();
    let response = api
        .router()
        .oneshot(
            Request::builder()
                .uri("/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response_json(response).await, json!({"status":"not_ready"}));
}

#[tokio::test]
async fn concurrent_request_limit_is_exact_and_returns_a_safe_failure() {
    let mut config = Config::default();
    config.runtime.max_concurrent_requests = ConcurrencyLimit::new(2).unwrap();
    let (_directory, boundary_api) = api(&config);
    let first = boundary_api.try_acquire_request_permit().unwrap();
    let second = boundary_api.try_acquire_request_permit().unwrap();
    assert!(matches!(
        boundary_api.try_acquire_request_permit(),
        Err(AdmissionError::AtCapacity)
    ));
    drop(second);
    assert!(boundary_api.try_acquire_request_permit().is_ok());
    drop(first);

    config.runtime.max_concurrent_requests = ConcurrencyLimit::new(1).unwrap();
    let (_directory, api) = api(&config);
    let held = api.try_acquire_request_permit().unwrap();
    let response = api
        .router()
        .oneshot(Request::builder().uri("/v1").body(Body::empty()).unwrap())
        .await
        .unwrap();
    drop(held);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers()[&REQUEST_ID_HEADER],
        "lf-0000000000000001"
    );
    let body = response_json(response).await;
    assert_eq!(body["error"]["code"], "concurrency_limit_exceeded");
    assert_eq!(body["error"]["request_id"], "lf-0000000000000001");
}

#[tokio::test]
async fn generated_ids_are_deterministic_unique_and_present_on_errors() {
    let (_directory, api) = api(&Config::default());
    let router = api.router();
    let first = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/missing")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let second = router
        .oneshot(
            Request::builder()
                .uri("/missing")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(first.status(), StatusCode::NOT_FOUND);
    assert_eq!(first.headers()[&REQUEST_ID_HEADER], "lf-0000000000000001");
    assert_eq!(second.headers()[&REQUEST_ID_HEADER], "lf-0000000000000002");
    let body = response_json(first).await;
    assert_eq!(body["error"]["code"], "route_not_found");
    assert_eq!(body["error"]["request_id"], "lf-0000000000000001");
    assert_eq!(body["error"]["details"], json!({}));
}

#[test]
fn request_id_accepts_exact_boundary_and_rejects_invalid_values() {
    let boundary = "a".repeat(MAX_REQUEST_ID_BYTES);
    assert_eq!(RequestId::parse(&boundary).unwrap().as_str(), boundary);
    assert_eq!(
        RequestId::parse(""),
        Err(RequestIdError::InvalidLength { actual: 0 })
    );
    assert_eq!(
        RequestId::parse(&"a".repeat(MAX_REQUEST_ID_BYTES + 1)),
        Err(RequestIdError::InvalidLength {
            actual: MAX_REQUEST_ID_BYTES + 1
        })
    );
    assert_eq!(
        RequestId::parse("has space"),
        Err(RequestIdError::InvalidCharacters)
    );
}

#[tokio::test]
async fn invalid_request_id_has_safe_envelope_and_generated_correlation_id() {
    let (_directory, api) = api(&Config::default());
    let response = api
        .router()
        .oneshot(
            Request::builder()
                .uri("/v1")
                .header(REQUEST_ID_HEADER, "not valid")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.headers()[&REQUEST_ID_HEADER],
        "lf-0000000000000001"
    );
    let body = response_json(response).await;
    assert_eq!(body["error"]["code"], "invalid_request_id");
    assert_eq!(body["error"]["request_id"], "lf-0000000000000001");
}

#[tokio::test]
async fn configured_body_limit_returns_safe_failure() {
    let mut config = Config::default();
    config.http.request_body_limit = RequestBodyLimit::new(4).unwrap();
    let (_directory, api) = api(&config);
    let response = api
        .router()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1")
                .header("content-length", "5")
                .body(Body::from("12345"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let body = response_json(response).await;
    assert_eq!(body["error"]["code"], "request_body_too_large");
    assert_eq!(body["error"]["request_id"], "lf-0000000000000001");
}

#[test]
fn service_and_storage_failures_map_to_stable_safe_categories() {
    let id = RequestId::parse("safe-id").unwrap();
    let not_found = HttpError::from(ServiceError::Repository(RepositoryError::NotFound));
    assert_eq!(not_found.status(), StatusCode::NOT_FOUND);
    assert_eq!(not_found.envelope(&id).error.code, "not_found");

    let internal = HttpError::from(RepositoryError::ReadFailed);
    assert_eq!(internal.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let rendered = serde_json::to_string(&internal.envelope(&id)).unwrap();
    assert!(!rendered.contains("SQL"));
    assert!(!rendered.contains("database"));
    assert!(!rendered.contains("path"));
    assert_eq!(internal.envelope(&id).error.code, "internal_error");
}

#[tokio::test]
async fn occupied_configured_address_is_a_typed_sanitized_bind_failure() {
    let mut config = Config::default();
    // TEST-NET-1 is non-local by definition, so an application cannot bind it.
    config.http.listen_addr = "192.0.2.1:9".parse().unwrap();
    let (_directory, api) = api(&config);
    let error = api.bind().await.unwrap_err();
    assert_eq!(error, ServerError::BindFailed);
    assert_eq!(error.to_string(), "could not bind the HTTP listener");
    assert!(
        !error
            .to_string()
            .contains(&config.http.listen_addr.to_string())
    );
}

async fn send_json(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Value,
) -> axum::response::Response {
    router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .header(REQUEST_ID_HEADER, "resource-test")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn primary_resources_create_read_and_paginate_as_canonical_json() {
    let (_directory, api) = api(&Config::default());
    let router = api.router();

    for (code, name, scale) in [("EUR", "Euro", 2), ("USD", "US Dollar", 6)] {
        let response = send_json(
            &router,
            "POST",
            "/v1/currencies",
            json!({"code":code,"name":name,"minor_unit_scale":scale}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(response.headers()[&REQUEST_ID_HEADER], "resource-test");
        assert_eq!(response_json(response).await["code"], code);
    }

    let first_page = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/currencies?page_size=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first_page.status(), StatusCode::OK);
    let first_page = response_json(first_page).await;
    assert_eq!(first_page["items"][0]["code"], "EUR");
    assert_eq!(first_page["next_cursor"], "EUR");

    let second_page = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/currencies?page_size=1&after=EUR")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let second_page = response_json(second_page).await;
    assert_eq!(second_page["items"][0]["code"], "USD");
    assert!(second_page["next_cursor"].is_null());
    let loaded_currency = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/currencies/USD")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(loaded_currency).await["minor_unit_scale"], 6);

    for (id, code, kind) in [
        ("00000000-0000-0000-0000-000000000001", "1000", "asset"),
        ("00000000-0000-0000-0000-000000000002", "2000", "liability"),
    ] {
        let response = send_json(
            &router,
            "POST",
            "/v1/accounts",
            json!({"id":id,"code":code,"name":format!("Account {code}"),"kind":kind}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED);
    }
    let accounts = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/accounts?page_size=1&after=1000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let accounts = response_json(accounts).await;
    assert_eq!(accounts["items"][0]["code"], "2000");
    assert!(accounts["next_cursor"].is_null());
    let loaded_account = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/accounts/00000000-0000-0000-0000-000000000001")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(loaded_account).await["kind"], "asset");

    let journal_id = "00000000-0000-0000-0000-000000000010";
    let journal = send_json(
        &router,
        "POST",
        "/v1/journal-transactions",
        json!({
            "id": journal_id,
            "occurred_at":{"year":2026,"month":8,"day":12},
            "postings":[
                {"id":"00000000-0000-0000-0000-000000000011","account_id":"00000000-0000-0000-0000-000000000001","direction":"debit","currency_code":"USD","minor_units":1250},
                {"id":"00000000-0000-0000-0000-000000000012","account_id":"00000000-0000-0000-0000-000000000002","direction":"credit","currency_code":"USD","minor_units":1250}
            ]
        }),
    )
    .await;
    assert_eq!(journal.status(), StatusCode::CREATED);
    let journal = response_json(journal).await;
    assert_eq!(journal["status"], "posted");
    assert_eq!(journal["occurred_at"], "2026-08-12");

    let loaded = router
        .oneshot(
            Request::builder()
                .uri(format!("/v1/journal-transactions/{journal_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(loaded.status(), StatusCode::OK);
    assert_eq!(response_json(loaded).await, journal);
}

#[tokio::test]
async fn malformed_payload_query_and_domain_values_have_stable_safe_errors() {
    let (_directory, api) = api(&Config::default());
    let router = api.router();
    let malformed = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/currencies")
                .header("content-type", "application/json")
                .body(Body::from("{"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response_json(malformed).await["error"]["code"],
        "invalid_json"
    );

    let query = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/currencies?page_size=nope")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(query).await["error"]["code"], "invalid_query");

    for uri in [
        "/v1/currencies?page_size=0",
        "/v1/currencies?page_size=1001",
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response_json(response).await["error"]["code"],
            "limit_exceeded"
        );
    }
    let invalid_cursor = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/currencies?page_size=1&after=usd")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_cursor.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response_json(invalid_cursor).await["error"]["code"],
        "invalid_request"
    );

    let invalid = send_json(
        &router,
        "POST",
        "/v1/currencies",
        json!({"code":"usd","name":"secret-db-path","minor_unit_scale":7}),
    )
    .await;
    let rendered = response_json(invalid).await.to_string();
    assert!(rendered.contains("invalid_request"));
    assert!(!rendered.contains("secret-db-path"));
}

#[tokio::test]
async fn conflicts_missing_relationships_and_not_found_are_classified() {
    let (_directory, api) = api(&Config::default());
    let router = api.router();
    let currency = json!({"code":"USD","name":"US Dollar","minor_unit_scale":2});
    assert_eq!(
        send_json(&router, "POST", "/v1/currencies", currency.clone())
            .await
            .status(),
        StatusCode::CREATED
    );
    let conflict = send_json(&router, "POST", "/v1/currencies", currency).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    assert_eq!(response_json(conflict).await["error"]["code"], "conflict");

    let missing_parent = send_json(
        &router,
        "POST",
        "/v1/accounts",
        json!({
            "id":"00000000-0000-0000-0000-000000000021",
            "code":"1100","name":"Child","kind":"asset",
            "parent_id":"00000000-0000-0000-0000-000000000099"
        }),
    )
    .await;
    assert_eq!(missing_parent.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        response_json(missing_parent).await["error"]["code"],
        "invalid_relationship"
    );

    let missing = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/accounts/00000000-0000-0000-0000-000000000099")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(response_json(missing).await["error"]["code"], "not_found");

    let unbalanced = send_json(
        &router,
        "POST",
        "/v1/journal-transactions",
        json!({
            "id":"00000000-0000-0000-0000-000000000030",
            "occurred_at":{"year":2026,"month":8,"day":12},
            "postings":[
                {"id":"00000000-0000-0000-0000-000000000031","account_id":"00000000-0000-0000-0000-000000000021","direction":"debit","currency_code":"USD","minor_units":10},
                {"id":"00000000-0000-0000-0000-000000000032","account_id":"00000000-0000-0000-0000-000000000021","direction":"credit","currency_code":"USD","minor_units":9}
            ]
        }),
    )
    .await;
    assert_eq!(unbalanced.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response_json(unbalanced).await["error"]["code"],
        "invalid_request"
    );
}

#[tokio::test]
async fn unavailable_storage_is_sanitized_at_a_real_endpoint() {
    let (directory, api) = api(&Config::default());
    let router = api.router();
    directory.close().unwrap();
    let response = router
        .oneshot(
            Request::builder()
                .uri("/v1/currencies/USD")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let rendered = response_json(response).await.to_string();
    assert!(rendered.contains("internal_error"));
    assert!(!rendered.contains("sqlite"));
    assert!(!rendered.contains("ledger.sqlite3"));
}

async fn seed_ledger(router: &axum::Router) {
    assert_eq!(
        send_json(
            router,
            "POST",
            "/v1/currencies",
            json!({"code":"USD","name":"US Dollar","minor_unit_scale":2})
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    for (id, code, kind) in [
        ("00000000-0000-0000-0000-000000000101", "1000", "asset"),
        ("00000000-0000-0000-0000-000000000102", "2000", "liability"),
    ] {
        assert_eq!(
            send_json(
                router,
                "POST",
                "/v1/accounts",
                json!({"id":id,"code":code,"name":code,"kind":kind})
            )
            .await
            .status(),
            StatusCode::CREATED
        );
    }
}

fn journal_body(id: &str, posting_suffix: (u16, u16), day: u8) -> Value {
    json!({
        "id":id, "occurred_at":{"year":2026,"month":8,"day":day},
        "postings":[
            {"id":format!("00000000-0000-0000-0000-{0:012}", posting_suffix.0),"account_id":"00000000-0000-0000-0000-000000000101","direction":"debit","currency_code":"USD","minor_units":500},
            {"id":format!("00000000-0000-0000-0000-{0:012}", posting_suffix.1),"account_id":"00000000-0000-0000-0000-000000000102","direction":"credit","currency_code":"USD","minor_units":500}
        ]
    })
}

#[tokio::test]
async fn lifecycle_and_operational_endpoints_persist_every_transition() {
    let (_directory, api) = api(&Config::default());
    let router = api.router();
    seed_ledger(&router).await;

    let journal_id = "00000000-0000-0000-0000-000000000110";
    let draft = send_json(
        &router,
        "POST",
        "/v1/journal-transactions/drafts",
        journal_body(journal_id, (111, 112), 10),
    )
    .await;
    assert_eq!(draft.status(), StatusCode::CREATED);
    assert_eq!(response_json(draft).await["status"], "draft");
    let posted = send_json(
        &router,
        "POST",
        &format!("/v1/journal-transactions/{journal_id}/post"),
        json!({}),
    )
    .await;
    assert_eq!(response_json(posted).await["status"], "posted");
    let repeated = send_json(
        &router,
        "POST",
        &format!("/v1/journal-transactions/{journal_id}/post"),
        json!({}),
    )
    .await;
    assert_eq!(repeated.status(), StatusCode::BAD_REQUEST);
    let voided = send_json(
        &router,
        "POST",
        &format!("/v1/journal-transactions/{journal_id}/void"),
        json!({}),
    )
    .await;
    assert_eq!(response_json(voided).await["status"], "voided");

    let period_id = "00000000-0000-0000-0000-000000000120";
    let period = send_json(&router, "POST", "/v1/accounting-periods", json!({"id":period_id,"start":{"year":2026,"month":1,"day":1},"end":{"year":2026,"month":12,"day":31}})).await;
    assert_eq!(period.status(), StatusCode::CREATED);
    let closed = send_json(
        &router,
        "POST",
        &format!("/v1/accounting-periods/{period_id}/close"),
        json!({}),
    )
    .await;
    assert_eq!(response_json(closed).await["status"], "closed");
    let reopened = send_json(
        &router,
        "POST",
        &format!("/v1/accounting-periods/{period_id}/reopen"),
        json!({}),
    )
    .await;
    assert_eq!(response_json(reopened).await["status"], "open");
    let loaded_period = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v1/accounting-periods/{period_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(loaded_period).await["status"], "open");

    let reconciliation_id = "00000000-0000-0000-0000-000000000130";
    let created = send_json(&router, "POST", "/v1/reconciliations", json!({"id":reconciliation_id,"account_id":"00000000-0000-0000-0000-000000000101","currency_code":"USD","statement_minor_units":0,"as_of":{"year":2026,"month":8,"day":12}})).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let compared = send_json(
        &router,
        "POST",
        &format!("/v1/reconciliations/{reconciliation_id}/compare"),
        json!({"currency_code":"USD","minor_units":0}),
    )
    .await;
    assert_eq!(response_json(compared).await["status"], "matched");
    let loaded_reconciliation = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v1/reconciliations/{reconciliation_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response_json(loaded_reconciliation).await["status"],
        "matched"
    );

    let balances = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/accounts/00000000-0000-0000-0000-000000000101/balances")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(balances).await, json!([]));
    let trial = router
        .oneshot(
            Request::builder()
                .uri("/v1/trial-balances/USD")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(trial).await, json!([]));
}

#[tokio::test]
async fn history_endpoints_use_bounded_deterministic_continuation_cursors() {
    let (_directory, api) = api(&Config::default());
    let router = api.router();
    seed_ledger(&router).await;
    for (id, suffix, day) in [
        ("00000000-0000-0000-0000-000000000140", (141, 142), 10),
        ("00000000-0000-0000-0000-000000000150", (151, 152), 11),
    ] {
        assert_eq!(
            send_json(
                &router,
                "POST",
                "/v1/journal-transactions",
                journal_body(id, suffix, day)
            )
            .await
            .status(),
            StatusCode::CREATED
        );
    }
    for (id, timestamp) in [
        ("00000000-0000-0000-0000-000000000160", 10),
        ("00000000-0000-0000-0000-000000000161", 10),
    ] {
        assert_eq!(send_json(&router, "POST", "/v1/audit-events", json!({"id":id,"recorded_at_unix_seconds":timestamp,"actor_id":"tester","summary":"changed ledger"})).await.status(), StatusCode::CREATED);
    }
    let loaded_event = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/audit-events/00000000-0000-0000-0000-000000000160")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response_json(loaded_event).await["summary"],
        "changed ledger"
    );
    let first = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/audit-events?page_size=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let first = response_json(first).await;
    assert_eq!(
        first["items"][0]["id"],
        "00000000-0000-0000-0000-000000000160"
    );
    let cursor = first["next_cursor"].as_str().unwrap();
    let second = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v1/audit-events?page_size=1&after={cursor}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response_json(second).await["items"][0]["id"],
        "00000000-0000-0000-0000-000000000161"
    );
    let journal = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/journal-transactions/history?page_size=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response_json(journal).await["next_cursor"],
        "2026-08-10,00000000-0000-0000-0000-000000000140"
    );

    for uri in [
        "/v1/audit-events?page_size=0",
        "/v1/audit-events?page_size=1001",
        "/v1/audit-events?page_size=1&after=bad",
        "/v1/journal-transactions/history?page_size=1&after=2026-02-30,bad",
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn lifecycle_invalid_relationship_not_found_and_storage_failure_are_safe() {
    let (directory, api) = api(&Config::default());
    let router = api.router();
    let invalid_period = send_json(&router, "POST", "/v1/accounting-periods", json!({"id":"bad","start":{"year":2026,"month":2,"day":30},"end":{"year":2025,"month":1,"day":1},"extra":true})).await;
    assert_eq!(
        response_json(invalid_period).await["error"]["code"],
        "invalid_json"
    );
    let missing = send_json(&router, "POST", "/v1/reconciliations", json!({"id":"00000000-0000-0000-0000-000000000170","account_id":"00000000-0000-0000-0000-000000000199","currency_code":"USD","statement_minor_units":0,"as_of":{"year":2026,"month":1,"day":1}})).await;
    assert_eq!(
        response_json(missing).await["error"]["code"],
        "invalid_relationship"
    );
    let absent = send_json(
        &router,
        "POST",
        "/v1/journal-transactions/00000000-0000-0000-0000-000000000199/void",
        json!({}),
    )
    .await;
    assert_eq!(absent.status(), StatusCode::NOT_FOUND);
    directory.close().unwrap();
    let failed = router
        .oneshot(
            Request::builder()
                .uri("/v1/audit-events?page_size=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let rendered = response_json(failed).await.to_string();
    assert!(rendered.contains("internal_error"));
    assert!(!rendered.contains("sqlite"));
}

#[tokio::test]
async fn requests_emit_severity_scoped_tracing_that_never_leaks_query_or_header_content() {
    let (buffer, _capture_guard) = begin_tracing_capture();

    let (_directory, api) = api(&Config::default());
    let router = api.router();

    let success = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1")
                .header(REQUEST_ID_HEADER, "trace-success")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(success.status(), StatusCode::OK);

    let not_found = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/does-not-exist")
                .header(REQUEST_ID_HEADER, "trace-not-found")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(not_found.status(), StatusCode::NOT_FOUND);

    // A caller-supplied request id containing a disallowed character (a
    // space) is rejected before it ever reaches a handler or a log line;
    // only the safely generated fallback id may appear in the trace.
    let invalid_id = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1")
                .header(REQUEST_ID_HEADER, "in valid id with a secret token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_id.status(), StatusCode::BAD_REQUEST);

    let query_leak_attempt = router
        .oneshot(
            Request::builder()
                .uri("/v1/accounts?page_size=1&after=super-secret-query-value")
                .header(REQUEST_ID_HEADER, "trace-query")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(query_leak_attempt.status(), StatusCode::OK);

    let logged = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
    // Normal: a successful request logs at INFO with its request id, method,
    // and path.
    assert!(logged.contains("http_request_completed"));
    assert!(logged.contains("INFO"));
    assert!(logged.contains("trace-success"));
    assert!(logged.contains("GET"));
    assert!(logged.contains("/v1"));
    // Boundary/failure: a 4xx response is logged at WARN, not INFO or ERROR.
    assert!(logged.contains("WARN"));
    assert!(logged.contains("trace-not-found"));
    // Invalid input: the rejected raw header value, including its embedded
    // secret-looking token, never reaches the log; only a generated id does.
    assert!(!logged.contains("in valid id with a secret token"));
    assert!(!logged.contains("secret token"));
    // Redaction: the query string (and any caller-supplied value within it)
    // is never logged, even though the request succeeded.
    assert!(logged.contains("trace-query"));
    assert!(!logged.contains("super-secret-query-value"));
    assert!(!logged.contains("page_size"));
    assert!(!logged.contains("after="));
}
