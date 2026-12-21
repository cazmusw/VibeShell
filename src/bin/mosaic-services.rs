#[path = "mosaic_services/runtime.rs"]
mod runtime;

use mosaic_shell_tools::diagnostics;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    diagnostics::install_panic_hook("services");
    diagnostics::event("services", "start", 0);
    let result = runtime::run();
    diagnostics::event("services", "exit", i32::from(result.is_err()));
    result
}
