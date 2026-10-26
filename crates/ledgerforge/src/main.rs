//! LedgerForge process entry point.

use std::process::ExitCode;
use std::{env, io};

use http_api::HttpApi;
use ledgerforge::{AdminError, BIN_NAME, Command, Invocation};
use persistence::{ConnectionManager, LedgerRepository};
use service::LedgerService;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let json_requested = ledgerforge::requests_json(&raw_args);
    let args = match ledgerforge::expand_standard_input(&raw_args, io::stdin().lock()) {
        Ok(args) => args,
        Err(error) => {
            if json_requested {
                eprint!(
                    "{}",
                    ledgerforge::format_error("invalid_stdin", &error.to_string())
                );
            } else {
                eprintln!("error: {error}");
            }
            return ExitCode::from(1);
        }
    };
    match ledgerforge::parse(&args) {
        Ok(Invocation::Help) => {
            print!("{}", ledgerforge::usage());
            ExitCode::SUCCESS
        }
        Ok(Invocation::Version) => {
            print!("{}", ledgerforge::version());
            ExitCode::SUCCESS
        }
        Ok(Invocation::Run(cli)) => {
            let format = cli.output_format;
            match run(cli)
                .await
                .and_then(|output| ledgerforge::format_success(format, output))
            {
                Ok(message) => {
                    print!("{message}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    if format == ledgerforge::OutputFormat::Json {
                        eprint!(
                            "{}",
                            ledgerforge::format_error("command_failed", &error.to_string())
                        );
                    } else {
                        eprintln!("error: {error}");
                    }
                    ExitCode::from(1)
                }
            }
        }
        Err(error) => {
            if json_requested {
                eprint!(
                    "{}",
                    ledgerforge::format_error("invalid_invocation", &error.to_string())
                );
            } else {
                eprintln!("error: {error}\n\nrun '{BIN_NAME} --help' for usage.");
            }
            ExitCode::from(2)
        }
    }
}

async fn run(cli: ledgerforge::Cli) -> Result<String, AdminError> {
    let config = ledgerforge::load_config(&cli, env::vars())?;
    match cli.command {
        Command::ConfigCheck => Ok("configuration is valid\n".to_string()),
        Command::Migrate => ledgerforge::migrate(&config).map(ledgerforge::migration_message),
        Command::Serve => {
            ledgerforge::init_tracing();
            ledgerforge::migrate(&config)?;
            let manager = ConnectionManager::new(&config.database.path);
            let service = LedgerService::new(LedgerRepository::new(manager));
            let api = HttpApi::new(&config, service);
            let listener = api.bind().await?;
            api.serve_with_shutdown(listener, shutdown_signal()).await?;
            Ok(String::new())
        }
        command => ledgerforge::execute_resource(&config, &command),
    }
}

/// Resolves once a real termination signal arrives, so the shipped binary
/// (which runs as container PID 1 under the exec-form Dockerfile entrypoint,
/// where an unhandled `SIGTERM` is never applied by the kernel's default
/// disposition) actually drains in-flight work through
/// `HttpApi::serve_with_shutdown` instead of being killed outright.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(stream) => stream,
            Err(_) => return std::future::pending().await,
        };
        let mut interrupt = match signal(SignalKind::interrupt()) {
            Ok(stream) => stream,
            Err(_) => return std::future::pending().await,
        };
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    }

    #[cfg(not(unix))]
    {
        let _ignored = tokio::signal::ctrl_c().await;
    }
}
