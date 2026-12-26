//! The Windows app (ADR 0025). A GUI app, so no console opens; the smoke test reads its
//! redirected stderr all the same.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(all(windows, not(loom)))]
mod dialogs;
#[cfg(all(windows, not(loom)))]
mod ports;
#[cfg(all(windows, not(loom)))]
mod shell;

fn main() {
    #[cfg(all(windows, not(loom)))]
    shell::run();
}
