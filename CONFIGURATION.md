# Configuration reference

LedgerForge resolves configuration once at startup. Values are applied from
lowest to highest priority:

1. Built-in defaults
2. An optional TOML configuration file
3. Environment variables
4. Command-line overrides

Every explicitly supplied source is validated before the next source is
applied. A valid higher-priority value therefore cannot conceal an invalid
lower-priority value. Unknown environment variables are ignored so callers can
pass a complete process environment; unknown file keys and command-line flags
are rejected.

## Settings

| TOML setting | Environment variable | Command-line override | Default | Accepted value |
|---|---|---|---:|---|
| `database.path` | `LEDGERFORGE_DATABASE_PATH` | `--database-path` | `ledgerforge.sqlite3` | Non-empty UTF-8 path without NUL bytes; at most 4,096 UTF-8 bytes |
| `http.listen_addr` | `LEDGERFORGE_HTTP_LISTEN_ADDR` | `--http-listen-addr` | `127.0.0.1:8080` | IP socket address with an explicit port, including IPv4 or bracketed IPv6 |
| `http.request_body_limit` | `LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT` | `--http-request-body-limit` | `1048576` | Integer bytes in `1..=16777216` |
| `runtime.max_concurrent_requests` | `LEDGERFORGE_MAX_CONCURRENT_REQUESTS` | `--max-concurrent-requests` | `64` | Integer in `1..=1024` |
| `runtime.shutdown_timeout_ms` | `LEDGERFORGE_SHUTDOWN_TIMEOUT_MS` | `--shutdown-timeout-ms` | `30000` | Integer milliseconds in `1..=300000` |
| `pagination.default_page_size` | `LEDGERFORGE_DEFAULT_PAGE_SIZE` | `--default-page-size` | `50` | Integer records in `1..=1000` |

The request-body limit multiplied by maximum concurrent requests must also be
at most 67,108,864 bytes (64 MiB). The defaults are exactly on this inclusive
aggregate boundary. Consequently, independently valid scalar values are not
necessarily valid together.

## TOML file

The file is optional. When a path is explicitly supplied, the file must exist,
be readable UTF-8 TOML, and be no larger than 65,536 bytes (64 KiB). Unknown
sections and keys are errors. Numeric settings may be TOML non-negative
integers or strings containing unsigned base-10 integers.

```toml
[database]
path = "ledgerforge.sqlite3"

[http]
listen_addr = "127.0.0.1:8080"
request_body_limit = 1048576

[runtime]
max_concurrent_requests = 64
shutdown_timeout_ms = 30000

[pagination]
default_page_size = 50
```

An explicitly supplied but missing, unreadable, oversized, malformed, or
invalidly encoded file fails startup. The loader reports a typed, sanitized
failure and does not fall back to defaults.

## Environment and command line

Environment variable names are exact and case-sensitive. Known variables may
appear only once in the environment pairs given to the loader. Command-line
values support both `--name value` and `--name=value`; configuration flags may
appear only once. Missing values, positional arguments, and unknown flags are
errors.

The configuration crate accepts environment pairs rather than reading the
process environment itself. The future application composition root is
responsible for collecting process variables and selecting the optional file.

## Errors and sensitive values

Construction and loading failures are typed as `ConfigError`, `ValueError`,
and `LoadError`. Invalid explicitly supplied values fail startup; they are not
silently clamped or replaced.

Database paths are sensitive because they can contain tenant names, deployment
layout, or credentials. `DatabasePath` and the complete `Config` redact them as
`[REDACTED]` in debug output. Display and debug forms of loading errors omit
database paths, configuration-file paths, and sensitive rejected values. Stable
setting names, bounds, and non-sensitive numeric values remain available for
diagnosis.

Code that directly constructs or mutates a `Config` must call
`Config::validate` before use. `ConfigLoader::load` always performs this final
whole-configuration validation after precedence resolution.
