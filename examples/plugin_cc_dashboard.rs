//! Test-only entry of the CC Dashboard plugin (naru task 3025): `cargo test`
//! builds this example so the host's tests can install the real plugin code,
//! under a temp `<home>/plugins/cc-dashboard/`, as a process. In the shipped
//! binary the same code runs as `naru plugin-run cc-dashboard`.

fn main() -> std::process::ExitCode {
    match naru_plugin_cc_dashboard::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cc-dashboard: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
