//! Standalone pass runner (spec 005). Selects the provider from `E2E_PROVIDER` (default:
//! infra-free stub) and runs the standalone-tagged scenarios; live ones skip when their
//! capabilities are absent.

fn main() {
    e2e_behavior::run_pass(e2e_behavior::registry::Pass::Standalone);
}
