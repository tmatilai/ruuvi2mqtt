//! The diagnostics that each cycle publishes.

use serde::Serialize;

use crate::battery::Battery;
use crate::mac::Mac;
use crate::scan::ScanStats;

/// The message on `<base_topic>/diagnostics/<hostname>`, published every
/// cycle. The times are in ms from the start of the cycle.
///
/// The test bed's checker parses it (`checker/src/diagnostics.rs`), so update
/// that too.
#[derive(Debug, Serialize)]
pub struct Diagnostics<'a> {
    /// The package version and the git commit.
    pub firmware: &'a str,
    /// The `publisher` in the readings.
    pub client_id: &'a str,
    pub chip: &'a str,
    /// The cycle counter (README.md, Diagnostics).
    pub cycle: u32,
    /// Of those, the ones that failed.
    pub cycles_failed: u32,
    /// Seconds since boot.
    pub uptime_s: u32,
    pub settings: Settings<'a>,
    /// The access point's signal, in dBm.
    pub wifi_rssi: Option<i8>,
    pub wifi_channel: Option<u8>,
    /// Which access point, as roaming may change it.
    pub wifi_bssid: Option<Mac>,
    pub wifi_cache: CacheUse,
    pub free_heap: u32,
    pub min_free_heap: u32,
    pub largest_free_block: u32,
    /// The reading, null when it failed. Left out without `BATTERY`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[allow(clippy::option_option)]
    pub battery: Option<Option<Battery>>,
    pub scan_start_ms: u32,
    pub scan_end_ms: u32,
    /// When Wi-Fi was up.
    pub wifi_ms: u32,
    /// When the broker accepted the connection.
    pub mqtt_ms: u32,
    /// When this message was built, just before it is published.
    pub cycle_ms: u32,
    #[serde(flatten)]
    pub scan: ScanStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Diagnostics<'_> {
    /// # Panics
    ///
    /// Never: the diagnostics are plain data, which always serializes.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
}

/// The build-time settings that the test bed compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Settings<'a> {
    /// `continuous` or `deep-sleep`.
    pub scan_mode: &'a str,
    /// Seconds.
    pub scan_duration: u32,
    /// `internal` or `external`. Left out when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub antenna: Option<&'a str>,
}

/// How Wi-Fi used the channel and BSSID cached in NVS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheUse {
    /// Connected with the cached channel and BSSID, without a full scan.
    Hit,
    /// Nothing cached yet, so a full scan.
    Miss,
    /// The cached values failed, so a full scan.
    Stale,
}

/// Returns an FNV-1a check over an image's ELF SHA-256 and its counts.
#[must_use]
pub fn counts_check(image: &[u8; 32], counts: [u32; 4]) -> u32 {
    image
        .iter()
        .copied()
        .chain(counts.into_iter().flat_map(u32::to_le_bytes))
        .fold(0x811c_9dc5, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: Mac = Mac([0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01]);

    fn diagnostics(scan: ScanStats) -> Diagnostics<'static> {
        Diagnostics {
            firmware: "ruuvi2mqtt-esp32 1.5.2-dev (c43f162)",
            client_id: "esp32-test",
            chip: "esp32c6",
            cycle: 42,
            cycles_failed: 3,
            uptime_s: 5,
            settings: Settings {
                scan_mode: "deep-sleep",
                scan_duration: 5,
                antenna: None,
            },
            wifi_rssi: Some(-61),
            wifi_channel: Some(6),
            wifi_bssid: Some(Mac([0x02, 0x11, 0x22, 0x33, 0x44, 0x55])),
            wifi_cache: CacheUse::Hit,
            free_heap: 151_000,
            min_free_heap: 98_000,
            largest_free_block: 72_000,
            battery: None,
            scan_start_ms: 180,
            scan_end_ms: 5190,
            wifi_ms: 1450,
            mqtt_ms: 2210,
            cycle_ms: 5230,
            scan,
            error: None,
        }
    }

    #[test]
    fn json() {
        let mut scan = ScanStats::default();
        scan.ruuvi(TAG, -78, 1210, false);
        scan.ruuvi(TAG, -74, 3800, true);
        scan.other(false);
        assert_eq!(
            diagnostics(scan).to_json(),
            concat!(
                r#"{"firmware":"ruuvi2mqtt-esp32 1.5.2-dev (c43f162)","client_id":"esp32-test","#,
                r#""chip":"esp32c6","cycle":42,"cycles_failed":3,"uptime_s":5,"#,
                r#""settings":{"scan_mode":"deep-sleep","scan_duration":5},"#,
                r#""wifi_rssi":-61,"wifi_channel":6,"wifi_bssid":"021122334455","#,
                r#""wifi_cache":"hit","free_heap":151000,"min_free_heap":98000,"largest_free_block":72000,"#,
                r#""scan_start_ms":180,"scan_end_ms":5190,"#,
                r#""wifi_ms":1450,"mqtt_ms":2210,"cycle_ms":5230,"#,
                r#""tags":{"aabbccddee01":{"rssi":-74,"adverts":2,"first_ms":1210}},"#,
                r#""adverts_before_wifi":1,"adverts_after_wifi":1,"#,
                r#""other_adverts_before_wifi":1,"other_adverts_after_wifi":0}"#
            )
        );
    }

    #[test]
    fn json_with_a_battery() {
        let diagnostics = Diagnostics {
            battery: Some(Battery::m5pm1(4012u16.to_le_bytes(), 0u16.to_le_bytes())),
            ..diagnostics(ScanStats::default())
        };
        assert!(diagnostics.to_json().contains(
            r#""largest_free_block":72000,"battery":{"mv":4012,"usb":false},"scan_start_ms":180,"#
        ));
    }

    #[test]
    fn json_with_an_error_and_all_settings() {
        let diagnostics = Diagnostics {
            settings: Settings {
                scan_mode: "deep-sleep",
                scan_duration: 8,
                antenna: Some("external"),
            },
            wifi_rssi: None,
            wifi_channel: None,
            wifi_bssid: None,
            wifi_cache: CacheUse::Stale,
            battery: Some(None),
            error: Some("BLE scan thread panicked".into()),
            ..diagnostics(ScanStats::default())
        };
        let json = diagnostics.to_json();
        assert!(json.contains(
            r#""settings":{"scan_mode":"deep-sleep","scan_duration":8,"antenna":"external"},"#
        ));
        assert!(json.contains(
            r#""wifi_rssi":null,"wifi_channel":null,"wifi_bssid":null,"wifi_cache":"stale","#
        ));
        assert!(json.contains(r#""largest_free_block":72000,"battery":null,"#));
        assert!(json.contains(r#""tags":{},"#));
        assert!(json.ends_with(r#","error":"BLE scan thread panicked"}"#));
    }

    #[test]
    fn counts_check_matches_only_the_same_image_and_counts() {
        let check = counts_check(&[7; 32], [42, 1, 3, 1]);
        assert_eq!(check, counts_check(&[7; 32], [42, 1, 3, 1]));
        assert_ne!(check, counts_check(&[8; 32], [42, 1, 3, 1]));
        assert_ne!(check, counts_check(&[7; 32], [42, 1, 4, 1]));
    }
}
