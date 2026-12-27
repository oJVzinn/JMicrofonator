pub mod library;
pub mod platform;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod playback;

#[cfg(all(feature = "desktop", target_os = "linux"))]
mod commands;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub use commands::run;
