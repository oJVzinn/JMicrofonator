#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux::{audio, keyboard};
#[cfg(target_os = "windows")]
pub(crate) use windows::{audio, keyboard};
