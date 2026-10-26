//! Black-box process-level acceptance and release-readiness tests.
//!
//! Every test spawns the actual compiled `ledgerforge` binary as a real OS
//! process bound to a real TCP socket and talks to it over a genuine
//! connection, proving the shipped artifact -- not an in-process test
//! harness -- serves HTTP requests, persists through a real restart
//! boundary, and shuts down gracefully on a real signal. `crates/http-api`
//! already covers the router's behavior in-process; this file only covers
//! what is observable solely from outside the compiled process.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn test_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "ledgerforge-acceptance-{}-{name}",
        std::process::id()
    ))
}

/// Binds an ephemeral port, reads it, and releases it immediately so a real
/// subprocess can bind the same real address; this is the standard technique
/// for obtaining a free real port ahead of spawning an external process.
fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    listener
        .local_addr()
        .expect("bound listener has a local address")
        .port()
}

struct HttpResponse {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// A minimal HTTP/1.1 client sufficient for this fixed, fully controlled
/// server: `HttpApi`'s router never streams or compresses a body, so every
/// response sent with `Connection: close` is exactly one read-to-EOF away
/// from being complete.
fn http_request(port: u16, method: &str, path: &str, json_body: Option<&Value>) -> HttpResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to the server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set a read timeout");
    let body = json_body.map(std::string::ToString::to_string);
    let mut request =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if let Some(body) = &body {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .expect("write the request head");
    if let Some(body) = &body {
        stream
            .write_all(body.as_bytes())
            .expect("write the request body");
    }
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .expect("read the full response before the server closes the connection");
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response has a header/body separator");
    let head = std::str::from_utf8(&raw[..header_end])
        .expect("headers are utf-8")
        .to_string();
    let status_line = head.lines().next().expect("response has a status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .expect("status line has a status code")
        .parse()
        .expect("status code is numeric");
    HttpResponse {
        status,
        head,
        body: raw[header_end + 4..].to_vec(),
    }
}

fn json_body(response: &HttpResponse) -> Value {
    serde_json::from_slice(&response.body).expect("response body is JSON")
}

/// Polls the real socket until the process accepts connections and answers
/// liveness successfully. Bounded so a genuinely broken server fails the
/// test quickly instead of hanging the suite; this is the unavoidable
/// technique for waiting on a real external process's startup, not an
/// arbitrary sleep standing in for deterministic behavior.
fn wait_until_ready(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            let response = http_request(port, "GET", "/health", None);
            if response.status == 200 {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the server did not become ready in time"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Server {
    child: Child,
    port: u16,
    database: PathBuf,
}

impl Server {
    fn spawn(name: &str, shutdown_timeout_ms: &str) -> Self {
        let port = free_port();
        let database = test_path(&format!("{name}.sqlite3"));
        let _ignored = std::fs::remove_file(&database);
        let child = Command::new(env!("CARGO_BIN_EXE_ledgerforge"))
            .env_clear()
            .args([
                "serve",
                "--database-path",
                database.to_str().expect("database path is utf-8"),
                "--http-listen-addr",
                &format!("127.0.0.1:{port}"),
                "--shutdown-timeout-ms",
                shutdown_timeout_ms,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn the ledgerforge binary");
        wait_until_ready(port);
        Server {
            child,
            port,
            database,
        }
    }

    fn bind_addr(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// Sends a real `SIGTERM` (the same signal `docker stop`/systemd/k8s
    /// send) to the real child process and waits for it to exit.
    fn terminate_gracefully(&mut self) -> std::process::ExitStatus {
        let status = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .expect("run kill -TERM against the child process");
        assert!(status.success(), "kill -TERM must be deliverable");
        self.child
            .wait()
            .expect("the terminated server process is waitable")
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ignored = self.child.kill();
        let _ignored = self.child.wait();
        let _ignored = std::fs::remove_file(&self.database);
    }
}

#[test]
fn real_http_requests_round_trip_and_persist_across_a_graceful_shutdown() {
    let mut server = Server::spawn("roundtrip", "5000");

    let health = http_request(server.port, "GET", "/health", None);
    assert_eq!(health.status, 200);
    assert_eq!(json_body(&health)["status"], "ok");

    let ready = http_request(server.port, "GET", "/ready", None);
    assert_eq!(ready.status, 200);
    assert_eq!(json_body(&ready)["status"], "ready");

    let metrics = http_request(server.port, "GET", "/metrics", None);
    assert_eq!(metrics.status, 200);
    let metrics_text = String::from_utf8(metrics.body).expect("metrics body is utf-8");
    assert!(metrics_text.contains("ledgerforge_http_requests_total"));

    let version_root = http_request(server.port, "GET", "/v1", None);
    assert_eq!(version_root.status, 200);
    assert_eq!(json_body(&version_root)["name"], "LedgerForge");
    assert!(version_root.header("x-request-id").is_some());

    let currency = http_request(
        server.port,
        "POST",
        "/v1/currencies",
        Some(&json!({"code": "USD", "name": "US Dollar", "minor_unit_scale": 2})),
    );
    assert_eq!(currency.status, 201);

    let cash_id = "00000000-0000-0000-0000-000000000101";
    let account = http_request(
        server.port,
        "POST",
        "/v1/accounts",
        Some(&json!({"id": cash_id, "code": "1000", "name": "Cash", "kind": "asset"})),
    );
    assert_eq!(account.status, 201);

    let revenue_id = "00000000-0000-0000-0000-000000000102";
    let revenue = http_request(
        server.port,
        "POST",
        "/v1/accounts",
        Some(&json!({"id": revenue_id, "code": "4000", "name": "Revenue", "kind": "revenue"})),
    );
    assert_eq!(revenue.status, 201);

    let journal_id = "00000000-0000-0000-0000-000000000201";
    let journal = http_request(
        server.port,
        "POST",
        "/v1/journal-transactions",
        Some(&json!({
            "id": journal_id,
            "occurred_at": {"year": 2026, "month": 8, "day": 19},
            "postings": [
                {"id": "00000000-0000-0000-0000-000000000301", "account_id": cash_id, "direction": "debit", "currency_code": "USD", "minor_units": 500},
                {"id": "00000000-0000-0000-0000-000000000302", "account_id": revenue_id, "direction": "credit", "currency_code": "USD", "minor_units": 500}
            ]
        })),
    );
    assert_eq!(journal.status, 201);
    assert_eq!(json_body(&journal)["status"], "posted");

    let loaded = http_request(
        server.port,
        "GET",
        &format!("/v1/journal-transactions/{journal_id}"),
        None,
    );
    assert_eq!(loaded.status, 200);
    assert_eq!(json_body(&loaded), json_body(&journal));

    let exit_status = server.terminate_gracefully();
    assert!(
        exit_status.success(),
        "a real SIGTERM must drain and exit cleanly, got {exit_status:?}"
    );
    assert!(
        TcpStream::connect(("127.0.0.1", server.port)).is_err(),
        "the real listener must be closed once the process has exited"
    );

    let database_text = server.database.to_string_lossy().into_owned();
    let read_back = Command::new(env!("CARGO_BIN_EXE_ledgerforge"))
        .env_clear()
        .args([
            "journal",
            "get",
            "--id",
            journal_id,
            "--database-path",
            &database_text,
        ])
        .output()
        .expect("run ledgerforge journal get against the persisted database");
    assert!(read_back.status.success());
    let read_back_text = String::from_utf8(read_back.stdout).expect("output is utf-8");
    assert!(read_back_text.starts_with(&format!(
        "journal {journal_id} | Posted | 2026-08-19 | 2 postings\n"
    )));
}

#[test]
fn graceful_shutdown_completes_even_at_the_minimum_configured_timeout_boundary() {
    let mut server = Server::spawn("minimum-shutdown-timeout", "1");
    let exit_status = server.terminate_gracefully();
    assert!(
        exit_status.success(),
        "an idle server must drain instantly even at the 1ms minimum ShutdownTimeout, got {exit_status:?}"
    );
    assert!(TcpStream::connect(("127.0.0.1", server.port)).is_err());
}

#[test]
fn a_malformed_body_over_a_real_socket_is_sanitized() {
    let mut server = Server::spawn("malformed-body", "2000");

    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set a read timeout");
    let body = b"{";
    stream
        .write_all(
            format!(
                "POST /v1/currencies HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .as_bytes(),
        )
        .expect("write request head");
    stream.write_all(body).expect("write malformed body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read the response");
    let text = String::from_utf8(raw).expect("response is utf-8");
    assert!(text.starts_with("HTTP/1.1 400"));
    assert!(text.contains("\"code\":\"invalid_json\""));
    assert!(text.to_lowercase().contains("x-request-id"));
    assert!(!text.contains("panicked"));
    assert!(!text.contains(&server.database.to_string_lossy().into_owned()));

    let exit_status = server.terminate_gracefully();
    assert!(exit_status.success());
}

#[test]
fn a_second_process_cannot_bind_an_already_used_real_address() {
    let mut server = Server::spawn("bind-conflict", "2000");
    let occupied_address = server.bind_addr();

    let second_database = test_path("bind-conflict-second.sqlite3");
    let _ignored = std::fs::remove_file(&second_database);
    let output = Command::new(env!("CARGO_BIN_EXE_ledgerforge"))
        .env_clear()
        .args([
            "serve",
            "--database-path",
            second_database.to_str().expect("path is utf-8"),
            "--http-listen-addr",
            &occupied_address,
        ])
        .output()
        .expect("run a second ledgerforge process against the same real address");
    let _ignored = std::fs::remove_file(&second_database);

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).expect("stderr is utf-8");
    assert!(stderr.contains("HTTP administration failed"));
    assert!(stderr.contains("could not bind the HTTP listener"));
    assert!(!stderr.contains(&occupied_address));
    assert!(!stderr.contains("panicked"));

    // The first server is unaffected by the failed second bind attempt and
    // still shuts down cleanly.
    let health = http_request(server.port, "GET", "/health", None);
    assert_eq!(health.status, 200);
    let exit_status = server.terminate_gracefully();
    assert!(exit_status.success());
}
