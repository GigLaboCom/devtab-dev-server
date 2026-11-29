//! `devtab-server-stdio --stdio`: a development helper, never packaged. It runs the companion's own start-up of the
//! server (`devtab_server::serve`) over stdin and stdout, so that a test gets a server in a process of its own — the
//! library keeps state for the whole process, and `devtabd` runs one server per process too. The test gives it the
//! environment `devtabd` gives itself (`devtab_server_client::setup::ServerEnv`); its state folder is
//! `OPENIDEA_SERVER_HOME`, its warnings go to stderr.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    if !std::env::args().skip(1).any(|a| a == "--stdio") {
        eprintln!("usage: devtab-server-stdio --stdio (a helper of the companion's tests)");
        return ExitCode::from(2);
    }
    let Some(server_home) = std::env::var_os("OPENIDEA_SERVER_HOME").map(PathBuf::from) else {
        eprintln!("devtab-server-stdio: OPENIDEA_SERVER_HOME is not set");
        return ExitCode::from(2);
    };
    devtab_server::log_to(std::io::stderr);
    devtab_server::set_globals(&server_home);
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        eprintln!("devtab-server-stdio: no runtime");
        return ExitCode::FAILURE;
    };
    let code = runtime.block_on(devtab_server::serve(
        server_home,
        tokio::io::stdin(),
        tokio::io::stdout(),
    ));
    runtime.shutdown_timeout(Duration::from_secs(1));
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
