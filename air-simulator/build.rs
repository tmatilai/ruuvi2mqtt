//! Exports the ESP-IDF build environment, and reruns when the settings change.

fn main() {
    // Exports the ESP-IDF build environment that embuild sets up.
    embuild::espidf::sysenv::output();
    for name in [
        "AIR_MAC",
        "AIR_SETS",
        "ANTENNA",
        "LED_MODE",
        "LED_TYPE",
        "LED_GPIO",
        "LED_ACTIVE_LOW",
        "LED_COLOR",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
}
