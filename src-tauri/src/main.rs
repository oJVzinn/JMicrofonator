#[cfg(target_os = "linux")]
fn main() {
    jmicrofonator::run();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("A interface desktop ainda é exclusiva do Linux. No Windows, use prototipo_windows.");
}
