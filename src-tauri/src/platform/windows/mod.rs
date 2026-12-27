pub mod audio;
pub mod keyboard;
#[cfg(any(feature = "desktop", test))]
pub(crate) mod mouse;
pub mod shortcuts;
