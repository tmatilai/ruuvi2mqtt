//! Pure-Rust modules with no ESP-IDF dependencies, so their unit tests run
//! on the host (`make test`).

pub mod air_index;
pub mod battery;
pub mod button;
pub mod config;
pub mod diagnostics;
pub mod homeassistant;
pub mod led_pattern;
pub mod mac;
pub mod ota;
pub mod payload;
pub mod roam;
pub mod scan;
pub mod status;
