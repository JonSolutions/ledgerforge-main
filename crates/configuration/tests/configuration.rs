#![allow(clippy::unwrap_used)]

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use configuration::{
    ConcurrencyLimit, Config, ConfigError, ConfigLoader, DatabasePath, FileReadErrorKind,
    LoadError, MAX_CONCURRENT_REQUESTS, MAX_CONFIG_FILE_BYTES, MAX_DATABASE_PATH_BYTES,
    MAX_IN_FLIGHT_REQUEST_BYTES, MAX_PAGE_SIZE, MAX_REQUEST_BODY_BYTES, MAX_SHUTDOWN_TIMEOUT,
    PageSize, RequestBodyLimit, ShutdownTimeout,
};
use tempfile::NamedTempFile;

#[test]
fn built_in_defaults_are_complete_and_deterministic() {
    let config = Config::default();

    assert_eq!(
        config.database.path.as_path().to_str(),
        Some("ledgerforge.sqlite3")
    );
    assert_eq!(config.http.listen_addr, "127.0.0.1:8080".parse().unwrap());
    assert_eq!(config.http.request_body_limit.get(), 1_048_576);
    assert_eq!(config.runtime.max_concurrent_requests.get(), 64);
    assert_eq!(
        config.runtime.shutdown_timeout.get(),
        Duration::from_secs(30)
    );
    assert_eq!(config.pagination.default_page_size.get(), 50);
    assert_eq!(config, Config::default());
}

#[test]
fn model_accepts_custom_valid_values() {
    let mut config = Config::default();
    config.database.path = DatabasePath::new("data/company.sqlite3").unwrap();
    config.http.listen_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 9_090);
    config.http.request_body_limit = RequestBodyLimit::new(2_048).unwrap();
    config.runtime.max_concurrent_requests = ConcurrencyLimit::new(8).unwrap();
    config.runtime.shutdown_timeout = ShutdownTimeout::new(Duration::from_millis(750)).unwrap();
    config.pagination.default_page_size = PageSize::new(25).unwrap();

    assert_eq!(
        config.database.path.as_path().to_str(),
        Some("data/company.sqlite3")
    );
    assert_eq!(config.http.listen_addr, "[::1]:9090".parse().unwrap());
    assert_eq!(config.http.request_body_limit.get(), 2_048);
    assert_eq!(config.runtime.max_concurrent_requests.get(), 8);
    assert_eq!(
        config.runtime.shutdown_timeout.get(),
        Duration::from_millis(750)
    );
    assert_eq!(config.pagination.default_page_size.get(), 25);
}

#[test]
fn every_inclusive_boundary_is_accepted() {
    assert_eq!(
        DatabasePath::new("x".repeat(MAX_DATABASE_PATH_BYTES))
            .unwrap()
            .as_path()
            .as_os_str()
            .len(),
        MAX_DATABASE_PATH_BYTES
    );
    assert_eq!(RequestBodyLimit::new(1).unwrap().get(), 1);
    assert_eq!(
        RequestBodyLimit::new(MAX_REQUEST_BODY_BYTES).unwrap().get(),
        MAX_REQUEST_BODY_BYTES
    );
    assert_eq!(ConcurrencyLimit::new(1).unwrap().get(), 1);
    assert_eq!(
        ConcurrencyLimit::new(MAX_CONCURRENT_REQUESTS)
            .unwrap()
            .get(),
        MAX_CONCURRENT_REQUESTS
    );
    assert_eq!(PageSize::new(1).unwrap().get(), 1);
    assert_eq!(PageSize::new(MAX_PAGE_SIZE).unwrap().get(), MAX_PAGE_SIZE);
    assert_eq!(
        ShutdownTimeout::new(Duration::from_millis(1))
            .unwrap()
            .get(),
        Duration::from_millis(1)
    );
    assert_eq!(
        ShutdownTimeout::new(MAX_SHUTDOWN_TIMEOUT).unwrap().get(),
        MAX_SHUTDOWN_TIMEOUT
    );
}

#[test]
fn database_path_rejects_invalid_input_without_echoing_it() {
    assert_eq!(
        DatabasePath::new("").unwrap_err(),
        ConfigError::EmptyDatabasePath
    );
    assert_eq!(
        DatabasePath::new("bad\0secret.sqlite3").unwrap_err(),
        ConfigError::DatabasePathContainsNul
    );

    let secret = "s".repeat(MAX_DATABASE_PATH_BYTES + 1);
    let error = DatabasePath::new(&secret).unwrap_err();
    assert_eq!(
        error,
        ConfigError::DatabasePathTooLong {
            max_bytes: MAX_DATABASE_PATH_BYTES,
            actual_bytes: MAX_DATABASE_PATH_BYTES + 1
        }
    );
    assert!(!error.to_string().contains(&secret));
}

#[test]
fn numeric_limits_reject_zero_and_values_above_their_caps() {
    assert!(matches!(
        RequestBodyLimit::new(0),
        Err(ConfigError::OutOfRange {
            setting: "request_body_limit",
            actual: 0,
            ..
        })
    ));
    assert!(
        matches!(RequestBodyLimit::new(MAX_REQUEST_BODY_BYTES + 1), Err(ConfigError::OutOfRange { setting: "request_body_limit", actual, .. }) if actual == MAX_REQUEST_BODY_BYTES + 1)
    );
    assert!(matches!(
        ConcurrencyLimit::new(MAX_CONCURRENT_REQUESTS + 1),
        Err(ConfigError::OutOfRange {
            setting: "max_concurrent_requests",
            ..
        })
    ));
    assert!(matches!(
        PageSize::new(MAX_PAGE_SIZE + 1),
        Err(ConfigError::OutOfRange {
            setting: "default_page_size",
            ..
        })
    ));
}

#[test]
fn timeout_rejects_zero_submillisecond_and_excessive_durations() {
    for invalid in [
        Duration::ZERO,
        Duration::from_nanos(999_999),
        MAX_SHUTDOWN_TIMEOUT + Duration::from_millis(1),
    ] {
        assert!(matches!(
            ShutdownTimeout::new(invalid),
            Err(ConfigError::InvalidShutdownTimeout { .. })
        ));
    }
}

#[test]
fn database_path_debug_output_does_not_expose_the_path() {
    let path = DatabasePath::new("private/customer-ledger.sqlite3").unwrap();
    let debug = format!("{path:?}");

    assert_eq!(debug, "DatabasePath([REDACTED])");
    assert!(!debug.contains("customer-ledger"));
}

#[test]
fn complete_configuration_debug_output_redacts_sensitive_values() {
    let mut config = Config::default();
    config.database.path = DatabasePath::new("private/acme-customer-ledger.sqlite3").unwrap();

    let debug = format!("{config:?}");

    assert!(debug.contains("Config"));
    assert!(debug.contains("[REDACTED]"));
    assert!(debug.contains("127.0.0.1:8080"));
    assert!(!debug.contains("private"));
    assert!(!debug.contains("acme-customer"));
}

#[test]
fn aggregate_in_flight_request_limit_accepts_normal_and_boundary_values() {
    let mut config = Config::default();
    assert_eq!(config.validate(), Ok(()));

    config.http.request_body_limit =
        RequestBodyLimit::new(MAX_IN_FLIGHT_REQUEST_BYTES / MAX_CONCURRENT_REQUESTS).unwrap();
    config.runtime.max_concurrent_requests =
        ConcurrencyLimit::new(MAX_CONCURRENT_REQUESTS).unwrap();

    assert_eq!(
        config.http.request_body_limit.get() * config.runtime.max_concurrent_requests.get(),
        MAX_IN_FLIGHT_REQUEST_BYTES
    );
    assert_eq!(config.validate(), Ok(()));
}

#[test]
fn aggregate_in_flight_request_limit_rejects_an_excessive_combination() {
    let mut config = Config::default();
    let request_body_bytes = MAX_IN_FLIGHT_REQUEST_BYTES / MAX_CONCURRENT_REQUESTS + 1;
    config.http.request_body_limit = RequestBodyLimit::new(request_body_bytes).unwrap();
    config.runtime.max_concurrent_requests =
        ConcurrencyLimit::new(MAX_CONCURRENT_REQUESTS).unwrap();

    assert_eq!(
        config.validate(),
        Err(ConfigError::InFlightRequestCapacityTooLarge {
            max_bytes: MAX_IN_FLIGHT_REQUEST_BYTES,
            request_body_bytes,
            concurrent_requests: MAX_CONCURRENT_REQUESTS,
        })
    );
}

fn config_file(contents: &str) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    std::fs::write(file.path(), contents).unwrap();
    file
}

#[test]
fn file_environment_and_cli_are_layered_over_defaults() {
    let file = config_file(
        r#"
            [database]
            path = "file.sqlite3"
            [http]
            listen_addr = "127.0.0.2:8100"
            request_body_limit = 2000
            [runtime]
            max_concurrent_requests = 20
            shutdown_timeout_ms = 2000
            [pagination]
            default_page_size = 20
        "#,
    );
    let environment = [
        ("LEDGERFORGE_DATABASE_PATH", "environment.sqlite3"),
        ("LEDGERFORGE_HTTP_LISTEN_ADDR", "127.0.0.3:8200"),
        ("LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT", "3000"),
        ("LEDGERFORGE_MAX_CONCURRENT_REQUESTS", "30"),
        ("LEDGERFORGE_SHUTDOWN_TIMEOUT_MS", "3000"),
        ("LEDGERFORGE_DEFAULT_PAGE_SIZE", "30"),
        ("UNRELATED", "ignored"),
    ]
    .map(|(key, value)| (key.to_owned(), value.to_owned()));
    let arguments = [
        "--database-path=cli.sqlite3",
        "--http-listen-addr",
        "127.0.0.4:8300",
        "--http-request-body-limit=4000",
        "--max-concurrent-requests=40",
        "--shutdown-timeout-ms=4000",
        "--default-page-size=40",
    ]
    .map(str::to_owned);

    let config = ConfigLoader::load(Some(file.path()), environment, &arguments).unwrap();

    assert_eq!(config.database.path.as_path(), Path::new("cli.sqlite3"));
    assert_eq!(config.http.listen_addr, "127.0.0.4:8300".parse().unwrap());
    assert_eq!(config.http.request_body_limit.get(), 4000);
    assert_eq!(config.runtime.max_concurrent_requests.get(), 40);
    assert_eq!(
        config.runtime.shutdown_timeout.get(),
        Duration::from_secs(4)
    );
    assert_eq!(config.pagination.default_page_size.get(), 40);
}

#[test]
fn absent_sources_preserve_defaults_and_partial_sources_preserve_other_fields() {
    assert_eq!(
        ConfigLoader::load(None, [], &[]).unwrap(),
        Config::default()
    );

    let file = config_file("[pagination]\ndefault_page_size = 75\n");
    let loaded = ConfigLoader::load(
        Some(file.path()),
        [("IGNORED".to_owned(), "value".to_owned())],
        &[],
    )
    .unwrap();
    assert_eq!(loaded.pagination.default_page_size.get(), 75);
    assert_eq!(loaded.database, Config::default().database);
    assert_eq!(loaded.http, Config::default().http);
    assert_eq!(loaded.runtime, Config::default().runtime);
}

#[test]
fn every_source_accepts_values_at_inclusive_limits() {
    let compatible_body_limit = MAX_IN_FLIGHT_REQUEST_BYTES / MAX_CONCURRENT_REQUESTS;
    let file = config_file(&format!(
        "[http]\nrequest_body_limit = {compatible_body_limit}\n[runtime]\nmax_concurrent_requests = {MAX_CONCURRENT_REQUESTS}\nshutdown_timeout_ms = 300000\n[pagination]\ndefault_page_size = {MAX_PAGE_SIZE}\n"
    ));
    let loaded = ConfigLoader::load(
        Some(file.path()),
        [("LEDGERFORGE_DATABASE_PATH".to_owned(), "x".to_owned())],
        &[],
    )
    .unwrap();
    assert_eq!(loaded.http.request_body_limit.get(), compatible_body_limit);
    assert_eq!(
        loaded.runtime.max_concurrent_requests.get(),
        MAX_CONCURRENT_REQUESTS
    );
    assert_eq!(loaded.runtime.shutdown_timeout.get(), MAX_SHUTDOWN_TIMEOUT);
    assert_eq!(loaded.pagination.default_page_size.get(), MAX_PAGE_SIZE);

    let arguments = [
        format!("--http-request-body-limit={MAX_REQUEST_BODY_BYTES}"),
        "--max-concurrent-requests=4".to_owned(),
    ];
    let loaded = ConfigLoader::load(None, [], &arguments).unwrap();
    assert_eq!(loaded.http.request_body_limit.get(), MAX_REQUEST_BODY_BYTES);
}

#[test]
fn toml_accepts_documented_string_scalars_and_ipv6_listener() {
    let file = config_file(
        r#"
            [http]
            listen_addr = "[::1]:8080"
            request_body_limit = "2048"
            [runtime]
            max_concurrent_requests = "8"
            shutdown_timeout_ms = "1250"
            [pagination]
            default_page_size = "25"
        "#,
    );

    let loaded = ConfigLoader::load(Some(file.path()), [], &[]).unwrap();

    assert_eq!(loaded.http.listen_addr, "[::1]:8080".parse().unwrap());
    assert_eq!(loaded.http.request_body_limit.get(), 2_048);
    assert_eq!(loaded.runtime.max_concurrent_requests.get(), 8);
    assert_eq!(
        loaded.runtime.shutdown_timeout.get(),
        Duration::from_millis(1_250)
    );
    assert_eq!(loaded.pagination.default_page_size.get(), 25);
}

#[test]
fn every_environment_setting_rejects_invalid_explicit_input() {
    let cases = [
        ("LEDGERFORGE_DATABASE_PATH", "", "database.path"),
        (
            "LEDGERFORGE_HTTP_LISTEN_ADDR",
            "localhost:8080",
            "http.listen_addr",
        ),
        (
            "LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT",
            "0",
            "http.request_body_limit",
        ),
        (
            "LEDGERFORGE_MAX_CONCURRENT_REQUESTS",
            "1025",
            "runtime.max_concurrent_requests",
        ),
        (
            "LEDGERFORGE_SHUTDOWN_TIMEOUT_MS",
            "300001",
            "runtime.shutdown_timeout_ms",
        ),
        (
            "LEDGERFORGE_DEFAULT_PAGE_SIZE",
            "not-a-number",
            "pagination.default_page_size",
        ),
    ];

    for (name, value, expected_setting) in cases {
        let error =
            ConfigLoader::load(None, [(name.to_owned(), value.to_owned())], &[]).unwrap_err();
        assert!(
            matches!(error, LoadError::InvalidValue { setting, .. } if setting == expected_setting),
            "unexpected error for {name}: {error:?}"
        );
    }
}

#[test]
fn configuration_file_size_limit_is_inclusive() {
    let prefix = "[pagination]\ndefault_page_size = 50\n#";
    let exact = format!(
        "{prefix}{}",
        "x".repeat(MAX_CONFIG_FILE_BYTES - prefix.len())
    );
    assert_eq!(exact.len(), MAX_CONFIG_FILE_BYTES);
    let exact_file = config_file(&exact);
    assert_eq!(
        ConfigLoader::load(Some(exact_file.path()), [], &[]).unwrap(),
        Config::default()
    );

    let oversized_file = config_file(&format!("{exact}x"));
    assert_eq!(
        ConfigLoader::load(Some(oversized_file.path()), [], &[]),
        Err(LoadError::ConfigFileTooLarge {
            max_bytes: MAX_CONFIG_FILE_BYTES,
            actual_bytes: MAX_CONFIG_FILE_BYTES + 1,
        })
    );
}

#[test]
fn invalid_explicit_values_fail_instead_of_falling_back() {
    let invalid_file = config_file("[http]\nunknown = 1\n");
    assert_eq!(
        ConfigLoader::load(Some(invalid_file.path()), [], &[]),
        Err(LoadError::InvalidConfigFile)
    );

    let error = ConfigLoader::load(
        None,
        [(
            "LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT".to_owned(),
            "not-a-number".to_owned(),
        )],
        &[],
    )
    .unwrap_err();
    assert!(matches!(
        error,
        LoadError::InvalidValue {
            setting: "http.request_body_limit",
            ..
        }
    ));

    let arguments = ["--default-page-size=0".to_owned()];
    assert!(matches!(
        ConfigLoader::load(None, [], &arguments),
        Err(LoadError::InvalidValue {
            setting: "pagination.default_page_size",
            ..
        })
    ));

    let arguments = ["--default-page-size=25".to_owned()];
    assert!(matches!(
        ConfigLoader::load(
            None,
            [(
                "LEDGERFORGE_DEFAULT_PAGE_SIZE".to_owned(),
                "invalid-even-though-overridden".to_owned(),
            )],
            &arguments,
        ),
        Err(LoadError::InvalidValue {
            setting: "pagination.default_page_size",
            ..
        })
    ));
}

#[test]
fn loader_validates_cross_field_constraints_after_precedence() {
    let environment = [
        (
            "LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT".to_owned(),
            MAX_REQUEST_BODY_BYTES.to_string(),
        ),
        (
            "LEDGERFORGE_MAX_CONCURRENT_REQUESTS".to_owned(),
            MAX_CONCURRENT_REQUESTS.to_string(),
        ),
    ];
    let error = ConfigLoader::load(None, environment, &[]).unwrap_err();
    assert!(matches!(
        error,
        LoadError::InvalidCombination {
            reason: ConfigError::InFlightRequestCapacityTooLarge { .. }
        }
    ));

    let file = config_file(&format!(
        "[http]\nrequest_body_limit = {MAX_REQUEST_BODY_BYTES}\n"
    ));
    let arguments = ["--max-concurrent-requests=4".to_owned()];
    let config = ConfigLoader::load(Some(file.path()), [], &arguments).unwrap();
    assert_eq!(config.http.request_body_limit.get(), MAX_REQUEST_BODY_BYTES);
    assert_eq!(config.runtime.max_concurrent_requests.get(), 4);
    assert_eq!(config.validate(), Ok(()));
}

#[test]
fn validation_failures_never_echo_sensitive_values() {
    let secret = "tenant-password=hunter2";
    let arguments = [format!("--database-path={secret}\0")];
    let error = ConfigLoader::load(None, [], &arguments).unwrap_err();

    assert!(!error.to_string().contains(secret));
    assert!(!format!("{error:?}").contains(secret));
}

#[test]
fn command_line_shape_errors_are_typed_and_deterministic() {
    let cases = [
        (
            vec!["customer-secret-value".to_owned()],
            LoadError::UnexpectedPositionalArgument,
        ),
        (
            vec!["--unknown=value".to_owned()],
            LoadError::UnknownArgument {
                argument: "--unknown".to_owned(),
            },
        ),
        (
            vec!["--database-path".to_owned()],
            LoadError::MissingArgumentValue {
                argument: "--database-path".to_owned(),
            },
        ),
        (
            vec![
                "--database-path".to_owned(),
                "--default-page-size=20".to_owned(),
            ],
            LoadError::MissingArgumentValue {
                argument: "--database-path".to_owned(),
            },
        ),
        (
            vec![
                "--default-page-size=10".to_owned(),
                "--default-page-size=20".to_owned(),
            ],
            LoadError::DuplicateArgument {
                argument: "--default-page-size".to_owned(),
            },
        ),
    ];
    for (arguments, expected) in cases {
        let result = ConfigLoader::load(None, [], &arguments);
        assert_eq!(result, Err(expected));
        assert!(!format!("{:?}", result.unwrap_err()).contains("customer-secret-value"));
    }
}

#[test]
fn duplicate_environment_keys_and_invalid_file_encoding_are_rejected() {
    let environment = [
        ("LEDGERFORGE_DEFAULT_PAGE_SIZE".to_owned(), "10".to_owned()),
        ("LEDGERFORGE_DEFAULT_PAGE_SIZE".to_owned(), "20".to_owned()),
    ];
    assert_eq!(
        ConfigLoader::load(None, environment, &[]),
        Err(LoadError::DuplicateEnvironmentVariable {
            name: "LEDGERFORGE_DEFAULT_PAGE_SIZE".to_owned(),
        })
    );

    let invalid_utf8 = NamedTempFile::new().unwrap();
    std::fs::write(invalid_utf8.path(), [0xff]).unwrap();
    assert_eq!(
        ConfigLoader::load(Some(invalid_utf8.path()), [], &[]),
        Err(LoadError::InvalidConfigFile)
    );
}

#[test]
fn file_failures_are_bounded_and_do_not_disclose_paths_or_values() {
    let missing = Path::new("private/secret-customer-config.toml");
    let error = ConfigLoader::load(missing.into(), [], &[]).unwrap_err();
    assert_eq!(
        error,
        LoadError::ConfigFileRead {
            kind: FileReadErrorKind::NotFound
        }
    );
    assert!(!error.to_string().contains("secret-customer"));

    let oversized = NamedTempFile::new().unwrap();
    std::fs::write(oversized.path(), vec![b'x'; MAX_CONFIG_FILE_BYTES + 1]).unwrap();
    assert_eq!(
        ConfigLoader::load(Some(oversized.path()), [], &[]),
        Err(LoadError::ConfigFileTooLarge {
            max_bytes: MAX_CONFIG_FILE_BYTES,
            actual_bytes: MAX_CONFIG_FILE_BYTES + 1,
        })
    );

    let secret = "customer-secret.sqlite3";
    let arguments = [format!("--database-path={secret}\0")];
    let error = ConfigLoader::load(None, [], &arguments).unwrap_err();
    assert!(!error.to_string().contains(secret));
}
