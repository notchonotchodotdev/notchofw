//! The Linux app (ADR 0026).

#[cfg(all(target_os = "linux", not(loom)))]
mod events;
#[cfg(all(target_os = "linux", not(loom)))]
mod instance;
#[cfg(all(target_os = "linux", not(loom)))]
mod ports;
#[cfg(all(target_os = "linux", not(loom)))]
mod settings_window;
#[cfg(all(target_os = "linux", not(loom)))]
mod shell;
#[cfg(all(target_os = "linux", not(loom)))]
mod status_item;

fn main() {
    #[cfg(all(target_os = "linux", not(loom)))]
    shell::run();
}
