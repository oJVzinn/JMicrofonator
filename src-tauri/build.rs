fn main() {
    #[cfg(feature = "desktop")]
    if matches!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("linux" | "windows")
    ) {
        tauri_build::build();
    }
}
