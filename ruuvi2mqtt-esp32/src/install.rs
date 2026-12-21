//! Writes an OTA update to the inactive app partition as its MQTT chunks
//! arrive, marks a new image valid once it has published, and logs a
//! rollback.

use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use esp_idf_svc::sys::{self, esp};
use log::{info, warn};
use ruuvi2mqtt_esp32::ota;

use crate::system;

/// An image being written to the inactive app partition. Dropping it before
/// [`Download::finish`] aborts the update.
pub struct Download {
    handle: sys::esp_ota_handle_t,
    partition: *const sys::esp_partition_t,
    size: usize,
    written: usize,
    /// The last progress logged, in tenths.
    logged: usize,
    started: Instant,
    /// The time spent in `esp_ota_write`, which erases and writes the flash.
    writing: Duration,
}

impl Download {
    /// Starts to write an image of `size` bytes, given its first chunk.
    /// Returns `None` when the board already runs that image.
    pub fn start(size: usize, first: &[u8]) -> anyhow::Result<Option<Self>> {
        let sha = ota::elf_sha256(first).context("The image has no app descriptor")?;
        if sha == *system::image_sha256() {
            return Ok(None);
        }
        let partition = unsafe { sys::esp_ota_get_next_update_partition(ptr::null()) };
        ensure!(!partition.is_null(), "No app partition to update");
        let capacity = unsafe { (*partition).size } as usize;
        ensure!(
            size <= capacity,
            "The image has {size} bytes, the app partition {capacity}"
        );
        let mut handle = 0;
        // Erases each sector as the image reaches it, instead of the whole
        // image up front, which would stall the MQTT connection.
        esp!(unsafe {
            sys::esp_ota_begin(
                partition,
                sys::OTA_WITH_SEQUENTIAL_WRITES as usize,
                &raw mut handle,
            )
        })
        .context("Failed to start the update")?;
        info!("Installing a {size}-byte image");
        Ok(Some(Self {
            handle,
            partition,
            size,
            written: 0,
            logged: 0,
            started: Instant::now(),
            writing: Duration::ZERO,
        }))
    }

    /// Writes the next chunk. Returns whether the image is complete.
    pub fn write(&mut self, chunk: &[u8]) -> anyhow::Result<bool> {
        ensure!(
            self.written + chunk.len() <= self.size,
            "The image is longer than its {} bytes",
            self.size
        );
        let start = Instant::now();
        esp!(unsafe { sys::esp_ota_write(self.handle, chunk.as_ptr().cast(), chunk.len()) })
            .context("Failed to write the image")?;
        self.writing += start.elapsed();
        self.written += chunk.len();
        let tenths = self.written * 10 / self.size;
        if tenths > self.logged {
            self.logged = tenths;
            info!("Installing: {} %", tenths * 10);
        }
        Ok(self.written == self.size)
    }

    /// Returns the percentage of the image written.
    pub fn percentage(&self) -> u8 {
        u8::try_from(self.written * 100 / self.size).unwrap_or(100)
    }

    /// Checks the image and its signature, and boots it at the next restart.
    pub fn finish(self) -> anyhow::Result<()> {
        if self.written != self.size {
            bail!("The image ended at {} of {} bytes", self.written, self.size);
        }
        info!(
            "Downloaded the image in {:.1} s, {:.1} s of it writing the flash",
            self.started.elapsed().as_secs_f32(),
            self.writing.as_secs_f32()
        );
        let (handle, partition) = (self.handle, self.partition);
        // `esp_ota_end` frees the handle whether or not it succeeds.
        std::mem::forget(self);
        esp!(unsafe { sys::esp_ota_end(handle) })
            .context("The image is invalid or not signed with a key that the firmware trusts")?;
        esp!(unsafe { sys::esp_ota_set_boot_partition(partition) })
            .context("Failed to select the new image")?;
        Ok(())
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        unsafe { sys::esp_ota_abort(self.handle) };
    }
}

/// Marks a new image valid, so that the bootloader keeps it. Until then, a
/// reset reverts to the previous image. Also allows the next update:
/// `esp_ota_begin` refuses while the running image is unconfirmed.
pub fn mark_valid() {
    static MARKED: AtomicBool = AtomicBool::new(false);
    if MARKED.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut state = 0;
    let running = unsafe { sys::esp_ota_get_running_partition() };
    if unsafe { sys::esp_ota_get_state_partition(running, &raw mut state) } != sys::ESP_OK
        || state != sys::esp_ota_img_states_t_ESP_OTA_IMG_PENDING_VERIFY
    {
        return;
    }
    match esp!(unsafe { sys::esp_ota_mark_app_valid_cancel_rollback() }) {
        Ok(()) => info!("The new image has published: keeping it"),
        Err(e) => warn!("Failed to mark the new image valid: {e}"),
    }
}

/// Logs a rollback at every boot until the next install. The bootloader
/// records the rollback in the state of the partition it left. Not
/// `esp_ota_get_last_invalid_partition`: it hashes the whole image, 300 ms on
/// every wake.
pub fn log_rollback() {
    let other = unsafe { sys::esp_ota_get_next_update_partition(ptr::null()) };
    let mut state = 0;
    if other.is_null()
        || unsafe { sys::esp_ota_get_state_partition(other, &raw mut state) } != sys::ESP_OK
    {
        return;
    }
    if state == sys::esp_ota_img_states_t_ESP_OTA_IMG_ABORTED
        || state == sys::esp_ota_img_states_t_ESP_OTA_IMG_INVALID
    {
        let label = unsafe { std::ffi::CStr::from_ptr((*other).label.as_ptr()) };
        warn!(
            "The image in {} failed and was rolled back",
            label.to_string_lossy()
        );
    }
}
