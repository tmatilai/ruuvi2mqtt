//! Board values that need ESP-IDF.

use std::ffi::CStr;
use std::sync::OnceLock;

use esp_idf_svc::partition::EspPartition;
use esp_idf_svc::sys;
use ruuvi2mqtt_esp32::{config, ota};

/// The connected access point.
pub fn ap_record() -> Option<sys::wifi_ap_record_t> {
    unsafe {
        let mut ap_info: sys::wifi_ap_record_t = std::mem::zeroed();
        if sys::esp_wifi_sta_get_ap_info(&raw mut ap_info) == sys::ESP_OK {
            Some(ap_info)
        } else {
            None
        }
    }
}

/// Free heap memory in bytes.
pub fn free_heap() -> u32 {
    unsafe { sys::esp_get_free_heap_size() }
}

/// Returns the lowest free heap since boot, in bytes.
pub fn min_free_heap() -> u32 {
    unsafe { sys::esp_get_minimum_free_heap_size() }
}

/// Returns the largest free heap block, in bytes.
pub fn largest_free_block() -> u32 {
    let bytes = unsafe { sys::heap_caps_get_largest_free_block(sys::MALLOC_CAP_DEFAULT) };
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

/// The ESP-IDF target, such as `esp32c6`.
pub fn chip() -> &'static str {
    CStr::from_bytes_with_nul(sys::CONFIG_IDF_TARGET)
        .ok()
        .and_then(|s| s.to_str().ok())
        .unwrap_or("unknown")
}

/// Returns the SHA-256 of the ELF file that the running image was made from.
pub fn image_sha256() -> &'static [u8; 32] {
    // SAFETY: the running app's descriptor is static.
    unsafe { &(*sys::esp_app_get_description()).app_elf_sha256 }
}

/// Returns whether the project's key signed the running image. Cached: the
/// check reads the flash.
pub fn release_signed() -> bool {
    static SIGNED: OnceLock<bool> = OnceLock::new();
    *SIGNED.get_or_init(|| signing_key_digests().contains(&ota::RELEASE_KEY_DIGEST))
}

/// Returns the SHA-256 of each key that signed the running image.
#[cfg(esp_idf_secure_signed_on_update_no_secure_boot)]
fn signing_key_digests() -> Vec<[u8; 32]> {
    /// `esp_image_sig_public_key_digests_t`, which esp-idf-sys doesn't bind.
    #[repr(C)]
    struct KeyDigests {
        key_digests: [[u8; 32]; sys::SOC_EFUSE_SECURE_BOOT_KEY_DIGESTS as usize],
        num_digests: core::ffi::c_uint,
    }
    unsafe extern "C" {
        fn esp_secure_boot_get_signature_blocks_for_running_app(
            digest_public_keys: bool,
            public_key_digests: *mut KeyDigests,
        ) -> sys::esp_err_t;
    }
    let mut digests = KeyDigests {
        key_digests: Default::default(),
        num_digests: 0,
    };
    // Reads the signature blocks without checking the image again.
    if unsafe { esp_secure_boot_get_signature_blocks_for_running_app(true, &raw mut digests) }
        != sys::ESP_OK
    {
        return Vec::new();
    }
    let count = (digests.num_digests as usize).min(digests.key_digests.len());
    digests.key_digests[..count].to_vec()
}

/// Without signed apps, as on the original ESP32, no key signs the image.
#[cfg(not(esp_idf_secure_signed_on_update_no_secure_boot))]
fn signing_key_digests() -> Vec<[u8; 32]> {
    Vec::new()
}

/// The contents of the `config` partition.
pub fn config_partition() -> anyhow::Result<Vec<u8>> {
    // SAFETY: only this function opens the partition, once at boot.
    let mut partition = unsafe { EspPartition::new("config") }?
        .ok_or_else(|| anyhow::anyhow!("No config partition. Flash the board with `make flash`"))?;
    let mut bytes = vec![0; config::PARTITION_SIZE.min(partition.size())];
    partition.read(0, &mut bytes)?;
    Ok(bytes)
}
