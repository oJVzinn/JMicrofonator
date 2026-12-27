#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn main() {
    jmicrofonator::run();
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn main() {
    eprintln!("A interface desktop está disponível no Linux e no Windows.");
}
