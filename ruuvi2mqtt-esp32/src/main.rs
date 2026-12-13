//! The continuous loop, the deep-sleep cycle, and the logger.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use esp_idf_svc::{
    eventloop::EspSystemEventLoop, hal::peripherals::Peripherals, log::EspIdfLogger,
    nvs::EspDefaultNvsPartition, sys, sys::EspError,
};
use log::{error, info, warn};
use ruuvi2mqtt_esp32::config::{self, Chip, Config};
use ruuvi2mqtt_esp32::diagnostics::{self, CacheUse, Diagnostics, Settings};
use ruuvi2mqtt_esp32::mac::Mac;

mod antenna;
mod ble;
mod gauge;
mod gpio;
mod install;
mod led;
mod mqtt;
mod settings;
mod system;
mod web;
mod wifi;

fn main() {
    // Required by esp-idf-svc: links esp-idf glue patches.
    sys::link_patches();

    log::set_max_level(log::LevelFilter::Info);
    log::set_logger(&AppLogger).unwrap();

    info!(
        "{} {} starting",
        env!("CARGO_PKG_NAME"),
        env!("BUILD_VERSION")
    );
    load_config();
    log::set_max_level(config::get().log_level);
    install::log_rollback();

    let reset_reason = unsafe { sys::esp_reset_reason() };

    // Deep sleep and reboot() continue the counts, other resets start them
    // over. So does another image: RTC memory keeps what it left there, in a
    // layout of its own, which fails the check.
    let continued = matches!(
        reset_reason,
        sys::esp_reset_reason_t_ESP_RST_DEEPSLEEP | sys::esp_reset_reason_t_ESP_RST_SW
    ) && COUNTS_CHECK.load(Ordering::Relaxed) == counts_check();

    // The LED blinks while the previous cycle failed, until this one
    // succeeds. That way the deep-sleep mode shows a failure in the next
    // wake, as it sleeps right after it.
    let failed_before = match reset_reason {
        sys::esp_reset_reason_t_ESP_RST_DEEPSLEEP | sys::esp_reset_reason_t_ESP_RST_SW => {
            continued && LAST_CYCLE_FAILED.load(Ordering::Relaxed) == 1
        }
        sys::esp_reset_reason_t_ESP_RST_PANIC
        | sys::esp_reset_reason_t_ESP_RST_INT_WDT
        | sys::esp_reset_reason_t_ESP_RST_TASK_WDT
        | sys::esp_reset_reason_t_ESP_RST_BROWNOUT => true,
        _ => false,
    };
    LAST_CYCLE_FAILED.store(1, Ordering::Relaxed);
    led::set_failed(failed_before);
    // The LED reads the button's settings from NVS, which this initializes.
    let nvs = EspDefaultNvsPartition::take();
    if let Err(e) = led::start() {
        warn!("LED failed: {e:#}");
    }

    // Only this thread uses the counts, so a plain load and store will do.
    let cycle = if continued {
        CYCLE.load(Ordering::Relaxed).wrapping_add(1)
    } else {
        1
    };
    CYCLE.store(cycle, Ordering::Relaxed);
    // A failed deep-sleep cycle may publish nothing, so the next wake counts
    // it.
    let cycles_failed = if continued {
        CYCLES_FAILED
            .load(Ordering::Relaxed)
            .wrapping_add(u32::from(
                failed_before && !config::get().ble_scan_continuous,
            ))
    } else {
        0
    };
    CYCLES_FAILED.store(cycles_failed, Ordering::Relaxed);
    if !config::get().ble_scan_continuous {
        web::set_previous_cycle(cycle.wrapping_sub(1), failed_before);
    }
    if !continued {
        DISCOVERY_PUBLISHED.store(0, Ordering::Relaxed);
    }

    // A panic or watchdog reset restarts main() immediately. Sleep instead, so
    // that a persistent failure costs one cycle per sleep period, not a boot
    // loop at over 100 mA that drains the battery.
    match reset_reason {
        sys::esp_reset_reason_t_ESP_RST_PANIC
        | sys::esp_reset_reason_t_ESP_RST_INT_WDT
        | sys::esp_reset_reason_t_ESP_RST_TASK_WDT => {
            warn!("Previous cycle crashed, skipping this one");
            sleep(sleep_secs());
        }
        // A weak battery browns out under Wi-Fi load. Give it time to recover.
        sys::esp_reset_reason_t_ESP_RST_BROWNOUT => {
            warn!("Previous cycle browned out (weak battery?), skipping this one");
            sleep(brownout_sleep_secs());
        }
        _ => {}
    }

    if config::get().ble_scan_continuous {
        info!(
            "Cycle: {}s continuous BLE scan",
            config::get().ble_scan_duration
        );
        let Err(e) = run_continuous(cycle, nvs);
        error!("Continuous scan failed: {e:#}");
        // A failed start used a cycle number too. The next boot counts only a
        // deep-sleep cycle's failure.
        CYCLES_FAILED.fetch_add(1, Ordering::Relaxed);
    } else {
        info!(
            "Cycle: {}s {} BLE scan, {}s deep sleep",
            config::get().ble_scan_duration,
            config::get().ble_scan_mode.as_str(),
            config::get().ble_sleep_duration
        );
        match run(cycle, nvs) {
            Ok(()) => LAST_CYCLE_FAILED.store(0, Ordering::Relaxed),
            Err(e) => error!("Cycle failed: {e:#}"),
        }
    }

    sleep(sleep_secs());
}

/// The diagnostics' `cycle`. Uninitialized RTC memory, which `esp_restart()`
/// keeps, unlike `.rtc.data`. `main()` sets it every boot.
#[link_section = ".rtc_noinit.cycle"]
static CYCLE: AtomicU32 = AtomicU32::new(0);

/// 1 until a cycle succeeds. Uninitialized, as `CYCLE`, so `main()` reads
/// it only after deep sleep or `reboot()`. The continuous mode restarts only
/// after a failure, so it never clears it.
#[link_section = ".rtc_noinit.last_cycle_failed"]
static LAST_CYCLE_FAILED: AtomicU8 = AtomicU8::new(0);

/// The failed cycles among `CYCLE`. Uninitialized, as `CYCLE`.
#[link_section = ".rtc_noinit.cycles_failed"]
static CYCLES_FAILED: AtomicU32 = AtomicU32::new(0);

/// 1 once the broker has the retained discovery configs, which deep sleep
/// then leaves out. Uninitialized, as `CYCLE`.
#[link_section = ".rtc_noinit.discovery_published"]
static DISCOVERY_PUBLISHED: AtomicU8 = AtomicU8::new(0);

/// The check over the counts above that `save_counts()` stored.
/// Uninitialized, as `CYCLE`.
#[link_section = ".rtc_noinit.counts_check"]
static COUNTS_CHECK: AtomicU32 = AtomicU32::new(0);

fn counts_check() -> u32 {
    diagnostics::counts_check(
        system::image_sha256(),
        [
            CYCLE.load(Ordering::Relaxed),
            u32::from(LAST_CYCLE_FAILED.load(Ordering::Relaxed)),
            CYCLES_FAILED.load(Ordering::Relaxed),
            u32::from(DISCOVERY_PUBLISHED.load(Ordering::Relaxed)),
        ],
    )
}

/// Lets the next boot continue the counts.
fn save_counts() {
    COUNTS_CHECK.store(counts_check(), Ordering::Relaxed);
}

/// Restarts the board. The next boot continues the counts.
fn reboot() -> ! {
    save_counts();
    unsafe { sys::esp_restart() }
}

/// Set while `sleep()` waits awake, so the cycle timeout doesn't fire.
static STAYING_AWAKE: AtomicBool = AtomicBool::new(false);

/// When the cycle timeout fires, in seconds since boot.
static DEADLINE_SECS: AtomicU32 = AtomicU32::new(u32::MAX);

/// Set to end the continuous mode's scan thread after its scan.
static STOP_SCANS: AtomicBool = AtomicBool::new(false);

/// Normal deep sleep between cycles.
fn sleep_secs() -> u64 {
    config::get().ble_sleep_duration.unsigned_abs().into()
}

/// One BLE scan.
fn scan_secs() -> u64 {
    config::get().ble_scan_duration.unsigned_abs().into()
}

/// How long to wait for the broker to accept the connection.
const MQTT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long to wait for the broker to acknowledge the publishes.
const MQTT_ACK_TIMEOUT: Duration = Duration::from_secs(5);

/// How long an install may wait for the next chunk of the image.
const INSTALL_STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Hard cap on awake time. The Wi-Fi and MQTT steps have their own timeouts,
/// but a task blocked on an event does not trip the task watchdog. In the
/// continuous mode, it is the time since the last cycle that scanned and
/// published, so one cycle may fail, as when Wi-Fi drops for a while.
fn cycle_timeout_secs() -> u32 {
    let config = config::get();
    let scans = if config.ble_scan_continuous { 2 } else { 1 };
    25 + wifi::full_scan_timeout_secs() + scans * config.ble_scan_duration.unsigned_abs()
}

/// Deep sleep after a brownout reset.
fn brownout_sleep_secs() -> u64 {
    4 * sleep_secs()
}

/// Enters deep sleep. On wake, the chip reboots, and `main()` runs afresh.
/// Deep sleep draws 5–10 µA, and the board awake over 100 mA.
///
/// Deep sleep turns off the chip's own USB port. While a computer is
/// connected to it, the board waits awake instead and restarts, so the port
/// stays up for flashing and monitoring. `esp_restart()` resets the CPU, not
/// the port.
///
/// In the continuous mode, only a crash, a brownout or a failure to start
/// gets here. That mode never deep sleeps, so the board waits awake, and the
/// LED blinks.
fn sleep(secs: u64) -> ! {
    if config::get().ble_scan_continuous || (config::get().usb_stay_awake && usb_host_connected()) {
        STAYING_AWAKE.store(true, Ordering::Relaxed);
        if config::get().ble_scan_continuous {
            led::set_failed(true);
            info!("Restarting in {secs}s");
        } else {
            led::off();
            info!("USB host connected, staying awake for {secs}s");
        }
        thread::sleep(Duration::from_secs(secs));
        reboot();
    }
    led::off();
    antenna::power_off();
    save_counts();
    info!("Entering deep sleep for {secs}s");
    unsafe { sys::esp_deep_sleep(secs * 1_000_000) }
}

/// A computer sends a USB frame every millisecond, a charger none.
#[cfg(esp_idf_soc_usb_serial_jtag_supported)]
fn usb_host_connected() -> bool {
    unsafe { sys::usb_serial_jtag_is_connected() }
}

#[cfg(not(esp_idf_soc_usb_serial_jtag_supported))]
fn usb_host_connected() -> bool {
    false
}

/// Milliseconds since `start`, for the diagnostics.
fn ms_since(start: Instant) -> u32 {
    ms_between(start, Instant::now())
}

fn ms_between(start: Instant, end: Instant) -> u32 {
    u32::try_from(end.saturating_duration_since(start).as_millis()).unwrap_or(u32::MAX)
}

fn uptime_secs() -> u32 {
    u32::try_from(unsafe { sys::esp_timer_get_time() } / 1_000_000).unwrap_or(u32::MAX)
}

/// Moves the cycle timeout to `cycle_timeout_secs()` from now.
fn extend_deadline() {
    DEADLINE_SECS.store(
        uptime_secs().saturating_add(cycle_timeout_secs()),
        Ordering::Relaxed,
    );
}

/// Starts the cycle timeout, which deep sleeps once the deadline has passed.
/// In the continuous mode, it restarts instead, unless a cycle succeeds first.
fn start_cycle_timeout() -> anyhow::Result<()> {
    extend_deadline();
    thread::Builder::new()
        .stack_size(4096)
        .spawn(|| loop {
            thread::sleep(Duration::from_secs(1));
            if timed_out() && !STAYING_AWAKE.load(Ordering::Relaxed) {
                error!("Cycle timed out after {}s", cycle_timeout_secs());
                if !config::get().ble_scan_continuous {
                    sleep(sleep_secs());
                }
                if !recovered() {
                    info!("Restarting");
                    reboot();
                }
            }
        })
        .context("Failed to spawn cycle timeout thread")?;
    Ok(())
}

/// A cycle that succeeds moves the deadline.
fn timed_out() -> bool {
    uptime_secs() > DEADLINE_SECS.load(Ordering::Relaxed)
}

/// After a cycle timeout, how long a cycle has to succeed: the sleep for
/// Wi-Fi and MQTT to reconnect, then the scan and the publish.
fn recovery_secs() -> u64 {
    sleep_secs() + scan_secs() + MQTT_CONNECT_TIMEOUT.as_secs() + MQTT_ACK_TIMEOUT.as_secs()
}

/// In the continuous mode, Wi-Fi and MQTT reconnect by themselves, so a cycle
/// gets time to succeed before a restart. Only a cycle that succeeds
/// cancels it, so that other failures, such as a broken BLE stack, still
/// restart.
fn recovered() -> bool {
    led::set_failed(true);
    info!("Restarting in {}s unless a cycle succeeds", recovery_secs());
    let until = Instant::now() + Duration::from_secs(recovery_secs());
    while timed_out() {
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(Duration::from_secs(1));
    }
    info!("A cycle succeeded, not restarting");
    // The scan loop may have cleared it before this set it.
    led::set_failed(false);
    true
}

/// One scan-connect-publish cycle, before deep sleep.
fn run(number: u32, nvs: Result<EspDefaultNvsPartition, EspError>) -> anyhow::Result<()> {
    let start = Instant::now();
    start_cycle_timeout()?;

    let peripherals = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let nvs = nvs?;

    antenna::select();

    // Wi-Fi and BLE share one 2.4 GHz radio. Scanning while Wi-Fi connects
    // saves a few seconds of active time per cycle, but until Wi-Fi has
    // connected, the scan gets only part of the airtime.
    let ble_handle = spawn_scan(start)?;

    let (_wifi, wifi_cache) = wifi::connect(peripherals.modem, sysloop, nvs)?;
    let wifi_ms = ms_since(start);
    ble::set_wifi_connected(true);

    let mut mqtt = mqtt::Mqtt::connect(DISCOVERY_PUBLISHED.load(Ordering::Relaxed) != 1)?;

    let (scan, error) = finish_scan(ble_handle, start);
    let cycle = Cycle {
        number,
        start,
        wifi_cache,
        wifi_ms,
    };
    // A failed scan is published too, but fails the cycle, so that the LED
    // blinks in the next wake.
    let scan_failed = error.is_some();
    publish(&mut mqtt, &cycle, scan, error)?;
    // A config that failed to publish doesn't fail the cycle, but the next
    // cycle tries again.
    if mqtt.discovery_published() {
        DISCOVERY_PUBLISHED.store(1, Ordering::Relaxed);
    }
    anyhow::ensure!(!scan_failed, "BLE scan failed");
    install::mark_valid();
    if mqtt.install_pending() {
        if install_image(mqtt) {
            restart();
        }
    } else {
        // Clears an invalid command.
        mqtt.finish_install();
    }
    Ok(())
}

/// Installs the pending image over a connection of its own, with a long
/// keepalive. Returns whether the new image is ready to boot.
fn install_image(mqtt: mqtt::Mqtt) -> bool {
    drop(mqtt);
    let connected = mqtt::Mqtt::connect_for_install()
        .and_then(|mut mqtt| mqtt.wait_connected(MQTT_CONNECT_TIMEOUT).map(|_| mqtt));
    // The readings are published, so the cycle succeeds. The retained command
    // retries the install in the next cycle.
    let mut mqtt = match connected {
        Ok(mqtt) => mqtt,
        Err(e) => {
            error!("{e:#}");
            return false;
        }
    };
    mqtt.start_install(INSTALL_STALL_TIMEOUT);
    // Each chunk moves the cycle timeout, so that a slow broker can finish
    // the image.
    if let Err(e) = mqtt.wait_install(INSTALL_STALL_TIMEOUT, extend_deadline) {
        error!("{e:#}");
    }
    mqtt.finish_install()
}

/// Boots the new image.
fn restart() -> ! {
    info!("Restarting into the new image");
    reboot()
}

/// Scans all the time, and publishes each scan's readings and diagnostics while
/// the next scan runs. Wi-Fi and MQTT stay connected. Returns only on a
/// failure to start.
fn run_continuous(
    mut number: u32,
    nvs: Result<EspDefaultNvsPartition, EspError>,
) -> anyhow::Result<Infallible> {
    start_cycle_timeout()?;

    let peripherals = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let nvs = nvs?;

    antenna::select();

    // One thread scans for good. The channel holds one scan, so that the
    // next one runs while this thread publishes.
    let (scan_tx, scans) = mpsc::sync_channel(1);
    thread::Builder::new()
        .stack_size(4096)
        .spawn(move || loop {
            let start = Instant::now();
            let result = ble::scan(start);
            let failed = result.is_err();
            if STOP_SCANS.load(Ordering::Relaxed) {
                ble::shutdown();
                return;
            }
            if scan_tx.send((start, result)).is_err() {
                return;
            }
            // A failed scan returns at once. Wait out the scan, so that the
            // cycle keeps its length and the diagnostics their rate.
            if failed {
                thread::sleep(Duration::from_secs(scan_secs()));
            }
        })
        .context("Failed to spawn BLE scan thread")?;

    // Show a bad spot from boot, not only after the first restart.
    led::set_wifi_down(true);
    let (_wifi, wifi_cache) = wifi::connect(peripherals.modem, sysloop.clone(), nvs)?;
    let _reconnect = wifi::keep_connected(&sysloop)?;
    // The board works without it.
    let web = web::start()
        .inspect_err(|e| warn!("Status page failed: {e:#}"))
        .ok();
    let mut mqtt = mqtt::Mqtt::connect(true)?;
    // Subscribes to the tag names for the page now, not after the first
    // scan. The cycles wait for the broker anyway.
    if let Err(e) = mqtt.wait_connected(MQTT_CONNECT_TIMEOUT) {
        warn!("{e:#}");
    }

    loop {
        CYCLE.store(number, Ordering::Relaxed);
        let (cycle_start, result) = scans.recv().context("BLE scan thread ended")?;
        let (result, error) = scan_result(result, cycle_start);
        let scan_failed = error.is_some();

        // Zero when Wi-Fi was up all along, the whole cycle when it was down.
        let wifi_ms = wifi::connected_since()
            .map_or_else(|| ms_since(cycle_start), |at| ms_between(cycle_start, at));
        let cycle = Cycle {
            number,
            start: cycle_start,
            wifi_cache,
            wifi_ms,
        };
        // A failed scan is published too, but doesn't count. That way a
        // broken BLE stack restarts the board, as a dead Wi-Fi does.
        let failed = match publish(&mut mqtt, &cycle, result, error) {
            Ok(()) => scan_failed,
            Err(e) => {
                error!("Cycle {number} failed: {e:#}");
                true
            }
        };
        if failed {
            CYCLES_FAILED.fetch_add(1, Ordering::Relaxed);
        } else {
            extend_deadline();
            install::mark_valid();
            if mqtt.install_pending() {
                install_alone(mqtt, &scans, web);
            }
            // Clears an invalid command.
            mqtt.finish_install();
        }
        led::set_failed(failed);
        web::cycle_done(failed);

        number = number.wrapping_add(1);
    }
}

/// Installs the pending image with the scan and the status page stopped, for
/// their heap (README, Installing), and restarts.
fn install_alone(
    mqtt: mqtt::Mqtt,
    scans: &mpsc::Receiver<(Instant, anyhow::Result<ble::Scan>)>,
    web: Option<web::Web>,
) -> ! {
    info!("Stopping the scan and the status page for the install");
    drop(web);
    STOP_SCANS.store(true, Ordering::Relaxed);
    // Until the scan thread has shut BLE down and ended.
    while scans.recv().is_ok() {}
    if install_image(mqtt) {
        restart();
    }
    info!("Restarting to scan again");
    reboot()
}

/// A cycle's values for the diagnostics, besides the scan's.
struct Cycle {
    number: u32,
    start: Instant,
    /// How Wi-Fi used its cache when it first connected.
    wifi_cache: CacheUse,
    /// When Wi-Fi was up, in ms from the start.
    wifi_ms: u32,
}

/// Publishes a cycle's readings and its diagnostics, once the broker has
/// accepted the connection, and waits for the broker to acknowledge them.
fn publish(
    mqtt: &mut mqtt::Mqtt,
    cycle: &Cycle,
    scan: ble::Scan,
    error: Option<String>,
) -> anyhow::Result<()> {
    // Before the wait, so that the status page has it without the broker too.
    let battery = gauge::read();
    let mqtt_ms = ms_between(cycle.start, mqtt.wait_connected(MQTT_CONNECT_TIMEOUT)?);

    for reading in &scan.readings {
        let topic = format!(
            "{}/{}",
            config::get().mqtt_base_topic.as_str(),
            reading.mac.to_topic_string()
        );
        match mqtt.publish(&topic, &reading.payload) {
            Ok(()) => info!("Updating: [{}]", reading.mac),
            Err(e) => error!("Failed to publish [{}]: {e}", reading.mac),
        }
    }

    let ap = system::ap_record();
    let diag = Diagnostics {
        firmware: concat!(env!("CARGO_PKG_NAME"), " ", env!("BUILD_VERSION")),
        client_id: config::get().mqtt_client_id.as_str(),
        chip: system::chip(),
        cycle: cycle.number,
        cycles_failed: CYCLES_FAILED.load(Ordering::Relaxed),
        uptime_s: uptime_secs(),
        settings: Settings {
            scan_mode: config::get().ble_scan_mode.as_str(),
            scan_duration: config::get().ble_scan_duration.unsigned_abs(),
            antenna: config::get().antenna.as_deref(),
        },
        wifi_rssi: ap.map(|ap| ap.rssi),
        wifi_channel: ap.map(|ap| ap.primary),
        wifi_bssid: ap.map(|ap| Mac::from(ap.bssid)),
        wifi_cache: cycle.wifi_cache,
        free_heap: system::free_heap(),
        min_free_heap: system::min_free_heap(),
        largest_free_block: system::largest_free_block(),
        battery,
        scan_start_ms: scan.started_ms,
        scan_end_ms: scan.finished_ms,
        wifi_ms: cycle.wifi_ms,
        mqtt_ms,
        cycle_ms: ms_since(cycle.start),
        scan: scan.stats,
        error,
    };
    let topic = format!(
        "{}/diagnostics/{}",
        config::get().mqtt_base_topic.as_str(),
        config::get().device_hostname.as_str(),
    );
    let payload = diag.to_json();
    info!("Diagnostics: {payload}");
    if let Err(e) = mqtt.publish(&topic, &payload) {
        error!("Failed to publish diagnostics: {e}");
    }

    mqtt.wait_published(MQTT_ACK_TIMEOUT)
}

fn spawn_scan(start: Instant) -> anyhow::Result<JoinHandle<anyhow::Result<ble::Scan>>> {
    thread::Builder::new()
        .stack_size(4096)
        .spawn(move || ble::scan(start))
        .context("Failed to spawn BLE scan thread")
}

/// Waits for the scan to finish.
fn finish_scan(
    handle: JoinHandle<anyhow::Result<ble::Scan>>,
    start: Instant,
) -> (ble::Scan, Option<String>) {
    match handle.join() {
        Ok(result) => scan_result(result, start),
        Err(_) => failed_scan("BLE scan thread panicked".to_string(), start),
    }
}

/// A failed scan is still reported in the diagnostics, so it returns the
/// error instead.
fn scan_result(result: anyhow::Result<ble::Scan>, start: Instant) -> (ble::Scan, Option<String>) {
    match result {
        Ok(scan) => (scan, None),
        Err(e) => failed_scan(format!("BLE scan failed: {e:#}"), start),
    }
}

fn failed_scan(error: String, start: Instant) -> (ble::Scan, Option<String>) {
    error!("{error}");
    let now = ms_since(start);
    let scan = ble::Scan {
        started_ms: now,
        finished_ms: now,
        ..ble::Scan::default()
    };
    (scan, Some(error))
}

/// Loads the configuration from the `config` partition. Without a valid one,
/// the board knows neither its network nor its LED, so it logs the errors
/// until `make config` writes one.
fn load_config() {
    let result = system::config_partition()
        .map_err(|e| vec![format!("{e:#}")])
        .and_then(|bytes| config::decode(&bytes).map_err(|e| vec![e]))
        .and_then(|values| {
            let chip = Chip::find(system::chip())
                .ok_or_else(|| vec![format!("Unknown chip: {}", system::chip())])?;
            Config::parse(&values, chip)
        });
    match result {
        Ok(loaded) => config::set(loaded),
        Err(errors) => loop {
            for e in &errors {
                error!("{e}");
            }
            thread::sleep(Duration::from_secs(10));
        },
    }
}

// config::CHIPS copies ESP-IDF's values for the host tool, which has no ESP-IDF.
const _: () = {
    let Some(chip) = Chip::find(env!("MCU")) else {
        panic!("config::CHIPS has no entry for MCU");
    };
    #[allow(clippy::cast_sign_loss)] // GPIO_NUM_MAX is positive
    let gpio_count = sys::gpio_num_t_GPIO_NUM_MAX as u32;
    assert!(
        chip.gpio_count == gpio_count && chip.wifi_5g == cfg!(esp_idf_soc_wifi_support_5g),
        "config::CHIPS differs from ESP-IDF for MCU"
    );
};

/// Applies `LOG_LEVEL` to this crate's modules. Library code logs at `Info`
/// at most, so that the debug logs show only this crate's.
struct AppLogger;

const APP_MODULE_PREFIX: &str = env!("CARGO_CRATE_NAME");

/// ESP-IDF's logger without a filter of its own: `AppLogger::enabled` filters.
static ESP_LOGGER: EspIdfLogger<()> = EspIdfLogger::new(());

impl log::Log for AppLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        let level = if metadata.target().starts_with(APP_MODULE_PREFIX) {
            config::try_get().map_or(log::LevelFilter::Info, |c| c.log_level)
        } else {
            log::LevelFilter::Info
        };
        metadata.level() <= level
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            ESP_LOGGER.log(record);
        }
    }

    fn flush(&self) {
        ESP_LOGGER.flush();
    }
}
