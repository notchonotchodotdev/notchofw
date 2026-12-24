//! `notcho-test-host`: the test host on stdio (spec §17). Exits 0 when stdin closes, 1 when the
//! connection closed with an error.

use std::process::ExitCode;

fn main() -> ExitCode {
    notcho_test_host::serve_stdio()
}
