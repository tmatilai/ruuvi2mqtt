//! The MQTT client: the connection, the publishes and their acknowledgements,
//! the discovery configs, and the OTA updates' commands, images and states.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use esp_idf_svc::mqtt::client::{
    Details, EspMqttClient, EspMqttConnection, EventPayload, LwtConfiguration, MessageId,
    MqttClientConfiguration, QoS,
};
use esp_idf_svc::sys;
use esp_idf_svc::tls::X509;
use log::{error, info, warn};
use ruuvi2mqtt_esp32::config;
use ruuvi2mqtt_esp32::homeassistant::{self, Board, Mode};
use ruuvi2mqtt_esp32::ota::{self, State};
use ruuvi2mqtt_esp32::payload;
use ruuvi2mqtt_esp32::status::DISCOVERY_TOPIC;

use crate::install::Download;
use crate::system;

/// How long clearing an install's command and image may take.
const MQTT_CLEAR_TIMEOUT: Duration = Duration::from_secs(10);

/// The value of `INSTALL_FAILED` after a failed install. Another image may
/// keep other data at the same address, which is unlikely to hold this value.
const INSTALL_FAILED_MAGIC: u32 = 0x1A57_FA11;

/// Set while the broker has the state of a failed install, so that the next
/// boot doesn't publish the idle state over it.
#[link_section = ".rtc_noinit.install_failed"]
static INSTALL_FAILED: AtomicU32 = AtomicU32::new(0);

/// Downloads of an image per install, so that a connection that keeps
/// dropping doesn't block the cycles.
const MAX_IMAGE_DOWNLOADS: u32 = 2;

/// Events forwarded from the event-loop thread to [`Mqtt`].
enum Event {
    Connected(Instant),
    Disconnected,
    Published(MessageId),
    /// A new install command, `None` when it was cleared, or why it is
    /// invalid.
    Command(Result<Option<ota::Command>, String>),
    /// More of the image is written: the percentage written.
    Progress(u8),
    /// The image is installed, or the reason why not.
    Installed(Result<(), String>),
}

/// MQTT client with its event loop running in a background thread.
pub struct Mqtt {
    client: EspMqttClient<'static>,
    events: mpsc::Receiver<Event>,
    /// When the broker accepted the connection, while it is up.
    connected_at: Option<Instant>,
    /// Publishes not yet acknowledged by the broker.
    pending: Vec<MessageId>,
    status_topic: String,
    /// The discovery configs, and in deep sleep the status to delete: topic
    /// and payload.
    discovery: Vec<(String, String)>,
    /// The last connect enqueued every discovery config.
    discovery_enqueued: bool,
    install_topic: String,
    /// The topic of `make ota`'s image for this board.
    board_image_topic: String,
    /// The `update` entity's state topic, when the board has the entity.
    state_topic: Option<String>,
    /// The progress last published, in tenths.
    reported: Option<u8>,
    /// The install command not yet carried out.
    command: Option<ota::Command>,
    /// Subscribed to the command's image on this connection.
    image_subscribed: bool,
    /// When the last chunk of the image arrived, or the subscribe to it.
    last_chunk_at: Option<Instant>,
    /// The outcome of the install, until [`Mqtt::finish_install`].
    installed: Option<Result<(), String>>,
}

impl Mqtt {
    /// Creates the client and starts to connect in the background.
    ///
    /// Call [`Mqtt::wait_connected`] before publishing. With `discovery`, it
    /// publishes the discovery configs on connect.
    pub fn connect(discovery: bool) -> anyhow::Result<Self> {
        Self::connect_with(discovery, false, Duration::from_secs(15))
    }

    /// Creates the client for an install. esp-mqtt sends no ping while it
    /// receives a message, and the broker drops a client that sends nothing
    /// for 1.5 times the keepalive, so 300 s fits a full app partition at
    /// 5 KB/s.
    pub fn connect_for_install() -> anyhow::Result<Self> {
        Self::connect_with(false, true, Duration::from_secs(300))
    }

    fn connect_with(discovery: bool, install: bool, keep_alive: Duration) -> anyhow::Result<Self> {
        let scheme = if config::get().mqtt_tls {
            "mqtts"
        } else {
            "mqtt"
        };
        let broker_url = format!(
            "{scheme}://{}:{}",
            config::get().mqtt_server.as_str(),
            config::get().mqtt_port
        );

        if config::get().mqtt_tls {
            if config::get().mqtt_tls_insecure {
                warn!("TLS hostname check is disabled (MQTT_TLS_INSECURE=true)");
            }
        } else if config::get().mqtt_ca.is_some() {
            warn!("MQTT_CA_FILE is set but TLS is disabled; the CA file is ignored");
        }

        // The deep-sleep mode leaves the broker every cycle, so it would be
        // offline most of the time.
        let status_topic = format!(
            "{}/status/{}",
            config::get().mqtt_base_topic.as_str(),
            config::get().mqtt_client_id.as_str()
        );
        let offline = payload::status(None);
        let lwt = config::get().ble_scan_continuous.then(|| LwtConfiguration {
            topic: &status_topic,
            payload: offline.as_bytes(),
            qos: QoS::AtLeastOnce,
            retain: true,
        });

        let cfg = MqttClientConfiguration {
            client_id: Some(config::get().mqtt_client_id.as_str()),
            username: config::get().mqtt_user.as_deref(),
            password: config::get().mqtt_password.as_deref(),
            keep_alive_interval: Some(keep_alive),
            // An image arrives in chunks of this size.
            buffer_size: 4096,
            out_buffer_size: 1024,
            server_certificate: config::get().mqtt_ca.as_deref().map(X509::pem),
            crt_bundle_attach: crt_bundle_attach(),
            skip_cert_common_name_check: config::get().mqtt_tls_insecure,
            lwt,
            ..Default::default()
        };

        let (client, connection) = EspMqttClient::new(&broker_url, &cfg)?;
        info!("Connecting to MQTT: {broker_url}");
        match (
            config::get().mqtt_user.as_deref(),
            config::get().mqtt_password.as_deref(),
        ) {
            (Some(user), Some(_)) => info!("MQTT login: user '{user}' with a password"),
            (Some(user), None) => info!("MQTT login: user '{user}' without a password"),
            (None, _) => info!("MQTT login: anonymous"),
        }

        let base_topic = config::get().mqtt_base_topic.as_str();
        let client_id = config::get().mqtt_client_id.as_str();
        let install_topic = ota::install_topic(base_topic, client_id);
        // `release_signed` reads the flash, so a deep-sleep wake without
        // discovery or an install skips it.
        let state_topic = ((discovery || install) && system::release_signed())
            .then(|| ota::state_topic(base_topic, client_id));
        let (tx, events) = mpsc::channel();
        let topic = install_topic.clone();
        thread::Builder::new()
            .stack_size(8192)
            .spawn(move || run_event_loop(connection, &tx, &topic))
            .context("Failed to spawn MQTT event-loop thread")?;

        Ok(Self {
            client,
            events,
            connected_at: None,
            pending: Vec::new(),
            discovery: if discovery {
                discovery_configs(&status_topic)
            } else {
                Vec::new()
            },
            status_topic,
            discovery_enqueued: false,
            install_topic,
            board_image_topic: ota::image_topic(base_topic, client_id),
            state_topic,
            reported: None,
            command: None,
            image_subscribed: false,
            last_chunk_at: None,
            installed: None,
        })
    }

    /// Waits until the broker has accepted the connection, and returns when
    /// it did. The client reconnects by itself.
    pub fn wait_connected(&mut self, timeout: Duration) -> anyhow::Result<Instant> {
        self.wait(timeout, |mqtt| mqtt.connected_at.is_some())?;
        self.connected_at
            .with_context(|| format!("MQTT connect timed out after {}s", timeout.as_secs()))
    }

    /// Publishes `payload` at least once. Acknowledgement is checked in
    /// [`Mqtt::wait_published`].
    pub fn publish(&mut self, topic: &str, payload: &str) -> anyhow::Result<()> {
        let id = self
            .client
            .publish(topic, QoS::AtLeastOnce, false, payload.as_bytes())?;
        self.pending.push(id);
        Ok(())
    }

    /// Waits until the broker has acknowledged all publishes. On a timeout,
    /// it stops waiting for them, so that the next wait doesn't.
    pub fn wait_published(&mut self, timeout: Duration) -> anyhow::Result<()> {
        let published = self.wait(timeout, |mqtt| mqtt.pending.is_empty())?;
        let unacknowledged = std::mem::take(&mut self.pending).len();
        ensure!(
            published,
            "{unacknowledged} publishes not acknowledged within {}s",
            timeout.as_secs()
        );
        Ok(())
    }

    /// Processes the events until `done` holds. Returns `false` on a timeout.
    ///
    /// It takes the queued events first, so that `done` sees the current
    /// state.
    fn wait(&mut self, timeout: Duration, done: impl Fn(&Self) -> bool) -> anyhow::Result<bool> {
        let deadline = Instant::now() + timeout;
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        while !done(self) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(remaining) {
                Ok(event) => self.handle(event),
                Err(RecvTimeoutError::Timeout) => return Ok(false),
                Err(RecvTimeoutError::Disconnected) => bail!("MQTT event loop ended"),
            }
        }
        Ok(true)
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Connected(at) => {
                self.connected_at = Some(at);
                // A clean session forgets the subscriptions, so this
                // subscribes again.
                self.image_subscribed = false;
                // Before the readings, so that a retained command arrives
                // before their acknowledgements, which deep sleep waits for.
                // Without signed apps, ESP-IDF would install any image.
                #[cfg(esp_idf_secure_signed_on_update_no_secure_boot)]
                if let Err(e) = self.client.subscribe(&self.install_topic, QoS::AtLeastOnce) {
                    warn!("Failed to subscribe to {}: {e}", self.install_topic);
                }
                // The tag names for the status page.
                if config::get().ble_scan_continuous {
                    if let Err(e) = self.client.subscribe(DISCOVERY_TOPIC, QoS::AtMostOnce) {
                        warn!("Failed to subscribe to {DISCOVERY_TOPIC}: {e}");
                    }
                    // Replaces `offline` after a reconnect. Not in `pending`:
                    // a lost status shouldn't fail the cycle.
                    let online = payload::status(Some(env!("BUILD_VERSION")));
                    if let Err(e) = self.client.publish(
                        &self.status_topic,
                        QoS::AtLeastOnce,
                        true,
                        online.as_bytes(),
                    ) {
                        warn!("Failed to publish the status: {e}");
                    }
                }
                self.publish_discovery();
            }
            Event::Disconnected => self.connected_at = None,
            Event::Published(id) => self.pending.retain(|&p| p != id),
            // A reconnect redelivers the command. After an install, only the
            // restart is left.
            Event::Command(_) if matches!(self.installed, Some(Ok(()))) => {}
            Event::Command(Ok(command)) => {
                // The broker redelivers the retained command after a
                // reconnect, when this connection may already be subscribed
                // to the image. Each subscribe makes the broker send the
                // retained image again.
                if command != self.command {
                    self.image_subscribed = false;
                }
                self.command = command;
                self.installed = None;
            }
            Event::Command(Err(e)) => {
                self.command = None;
                self.installed = Some(Err(e));
            }
            Event::Progress(percentage) => {
                self.last_chunk_at = Some(Instant::now());
                self.report_progress(percentage);
            }
            Event::Installed(result) => self.installed = Some(result),
        }
    }

    /// Returns whether a valid install command is waiting, without
    /// subscribing to its image.
    pub fn install_pending(&mut self) -> bool {
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        self.command.is_some() && self.installed.is_none()
    }

    /// Subscribes to the image of a pending install command, and returns
    /// whether there is one. Fails the install when no chunk of the image has
    /// arrived within `stall`. Call it once the firmware is marked valid: the
    /// event loop writes the image as soon as it arrives.
    pub fn start_install(&mut self, stall: Duration) -> bool {
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        if self.installed.is_none()
            && self.image_subscribed
            && self.last_chunk_at.is_some_and(|at| at.elapsed() > stall)
        {
            self.installed = Some(Err(stalled(stall)));
        }
        if self.installed.is_some() {
            return true;
        }
        if self.command.is_none() {
            return false;
        }
        self.subscribe_image();
        true
    }

    /// Subscribes to the command's image once per command and connection:
    /// each subscribe redelivers the retained image from its start.
    fn subscribe_image(&mut self) {
        let Some(command) = &self.command else {
            return;
        };
        if self.image_subscribed || self.connected_at.is_none() {
            return;
        }
        info!("Install command: image on {}", command.image);
        match self.client.subscribe(&command.image, QoS::AtLeastOnce) {
            Ok(_) => {
                self.image_subscribed = true;
                self.last_chunk_at = Some(Instant::now());
                self.report_progress(0);
            }
            Err(e) => warn!("Failed to subscribe to {}: {e}", command.image),
        }
    }

    /// Waits for the install to end, as long as the image keeps arriving.
    /// `progress` runs on each chunk.
    pub fn wait_install(&mut self, stall: Duration, progress: impl Fn()) -> anyhow::Result<()> {
        while self.installed.is_none() {
            match self.events.recv_timeout(stall) {
                Ok(event) => {
                    if matches!(event, Event::Progress(_)) {
                        progress();
                    }
                    self.handle(event);
                    self.subscribe_image();
                }
                Err(RecvTimeoutError::Timeout) => self.installed = Some(Err(stalled(stall))),
                Err(RecvTimeoutError::Disconnected) => bail!("MQTT event loop ended"),
            }
        }
        Ok(())
    }

    /// Publishes the install's progress at each tenth of the image. Not in
    /// `pending`: a lost progress must not fail the install.
    fn report_progress(&mut self, percentage: u8) {
        let tenths = percentage / 10;
        if self.reported.is_some_and(|reported| reported >= tenths) {
            return;
        }
        let Some(topic) = &self.state_topic else {
            return;
        };
        self.reported = Some(tenths);
        INSTALL_FAILED.store(0, Ordering::Relaxed);
        let payload = ota::state(
            &ota::installed_version(env!("BUILD_VERSION")),
            State::Installing { percentage },
        );
        if let Err(e) = self
            .client
            .publish(topic, QoS::AtMostOnce, true, payload.as_bytes())
        {
            warn!("Failed to publish the install's progress: {e}");
        }
    }

    /// Clears the install command of an install that has ended, and the image
    /// of `make ota`. Keeps a release image for the other boards. Publishes a
    /// failure to the `update` entity. Returns whether the new image is ready to
    /// boot.
    pub fn finish_install(&mut self) -> bool {
        let Some(result) = self.installed.take() else {
            return false;
        };
        let image = self.command.take().map(|command| command.image);
        if let Some(image) = &image {
            let _ = self.client.unsubscribe(image);
        }
        let board_image = image.filter(|image| *image == self.board_image_topic);
        let mut publishes = vec![(self.install_topic.clone(), String::new())];
        publishes.extend(board_image.map(|image| (image, String::new())));
        // After a successful install, the new image publishes its state.
        let failed_state = match (&self.state_topic, &result) {
            (Some(topic), Err(e)) => {
                let version = ota::installed_version(env!("BUILD_VERSION"));
                publishes.push((topic.clone(), ota::state(&version, State::Failed(e))));
                true
            }
            _ => false,
        };
        for (topic, payload) in &publishes {
            match self
                .client
                .publish(topic, QoS::AtLeastOnce, true, payload.as_bytes())
            {
                Ok(id) => self.pending.push(id),
                Err(e) => warn!("Failed to publish {topic}: {e}"),
            }
        }
        match self.wait_published(MQTT_CLEAR_TIMEOUT) {
            Ok(()) if failed_state => INSTALL_FAILED.store(INSTALL_FAILED_MAGIC, Ordering::Relaxed),
            Ok(()) => {}
            Err(e) => warn!("{e:#}"),
        }
        match result {
            Ok(()) => {
                info!("The new image is installed");
                true
            }
            Err(e) => {
                error!("The install failed: {e}");
                false
            }
        }
    }

    /// Deep sleep waits for the broker to acknowledge them, so that the next
    /// cycles can leave them out.
    fn publish_discovery(&mut self) {
        self.discovery_enqueued = true;
        for (topic, json) in &self.discovery {
            match self
                .client
                .publish(topic, QoS::AtLeastOnce, true, json.as_bytes())
            {
                Ok(id) if !config::get().ble_scan_continuous => self.pending.push(id),
                Ok(_) => {}
                Err(e) => {
                    warn!("Failed to publish {topic}: {e}");
                    self.discovery_enqueued = false;
                }
            }
        }
    }

    /// Whether the broker has every discovery config, once
    /// [`Mqtt::wait_published`] has succeeded.
    pub fn discovery_published(&self) -> bool {
        self.discovery_enqueued
    }
}

fn stalled(stall: Duration) -> String {
    format!("No more of the image within {}s", stall.as_secs())
}

fn discovery_configs(status_topic: &str) -> Vec<(String, String)> {
    let release_key = system::release_signed();
    let mut configs = homeassistant::configs(&Board {
        client_id: config::get().mqtt_client_id.as_str(),
        hostname: config::get().device_hostname.as_str(),
        base_topic: config::get().mqtt_base_topic.as_str(),
        version: env!("BUILD_VERSION"),
        chip: system::chip(),
        mode: if config::get().ble_scan_continuous {
            Mode::Continuous
        } else {
            // Three cycles, and half a cycle more, as a cycle is also awake
            // before and after its scan.
            Mode::DeepSleep {
                expire_after: (config::get().ble_scan_duration + config::get().ble_sleep_duration)
                    .unsigned_abs()
                    * 7
                    / 2,
            }
        },
        battery: config::get().battery_gauge,
        release_key,
    });
    // Without the entity, deletes the state of an earlier image.
    let state = if !release_key {
        Some(String::new())
    } else if install_failed() {
        None
    } else {
        Some(ota::state(
            &ota::installed_version(env!("BUILD_VERSION")),
            State::Idle,
        ))
    };
    if let Some(state) = state {
        configs.push((
            ota::state_topic(
                config::get().mqtt_base_topic.as_str(),
                config::get().mqtt_client_id.as_str(),
            ),
            state,
        ));
    }
    // Deep sleep has no status. Deletes the one that the continuous mode
    // left, which would stay offline.
    if !config::get().ble_scan_continuous {
        configs.push((status_topic.to_string(), String::new()));
    }
    configs
}

/// Returns whether the broker has the state of an install that failed before
/// this boot. `INSTALL_FAILED` holds its value only after `esp_restart()` or
/// deep sleep.
fn install_failed() -> bool {
    let reason = unsafe { sys::esp_reset_reason() };
    matches!(
        reason,
        sys::esp_reset_reason_t_ESP_RST_SW | sys::esp_reset_reason_t_ESP_RST_DEEPSLEEP
    ) && INSTALL_FAILED.load(Ordering::Relaxed) == INSTALL_FAILED_MAGIC
}

/// Uses ESP-IDF's CA certificate bundle when TLS is on without
/// `MQTT_CA_FILE`.
fn crt_bundle_attach(
) -> Option<unsafe extern "C" fn(conf: *mut core::ffi::c_void) -> esp_idf_svc::sys::esp_err_t> {
    if config::get().mqtt_tls && config::get().mqtt_ca.is_none() {
        Some(esp_idf_svc::sys::esp_crt_bundle_attach)
    } else {
        None
    }
}

/// Drives the MQTT event loop to keep the connection alive, and forwards the
/// events [`Mqtt`] waits for.
fn run_event_loop(
    mut connection: EspMqttConnection,
    events: &mpsc::Sender<Event>,
    install_topic: &str,
) {
    let mut install = Install::default();
    while let Ok(event) = connection.next() {
        let event = match event.payload() {
            EventPayload::Connected(_) => {
                info!("Connected to MQTT");
                // The main thread may be waiting for the scan, so it
                // processes the event later.
                Event::Connected(Instant::now())
            }
            EventPayload::Disconnected => {
                info!("Disconnected from MQTT");
                Event::Disconnected
            }
            EventPayload::Published(id) => Event::Published(id),
            EventPayload::Received {
                topic: Some(topic),
                data,
                details: Details::Complete,
                ..
            } if topic == install_topic => {
                let command = ota::Command::parse(data);
                let image = command
                    .as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .map(|c| c.image.clone());
                // A reconnect redelivers the command, and the image's earlier
                // downloads still count.
                let downloads = if image.is_some() && image == install.image {
                    install.downloads
                } else {
                    0
                };
                install = Install {
                    image,
                    download: None,
                    downloads,
                };
                Event::Command(command)
            }
            EventPayload::Received {
                topic,
                data,
                details,
                ..
            } if install.receives(topic) => match install.receive(topic.is_some(), data, details) {
                Some(event) => event,
                None => continue,
            },
            EventPayload::Received {
                topic: Some(topic),
                data,
                details: Details::Complete,
                ..
            } => {
                crate::web::discovery(topic, data);
                continue;
            }
            // The serial port can't keep up with an image's data.
            EventPayload::Received {
                topic,
                data,
                details,
                ..
            } => {
                log::debug!(
                    "MQTT message on {topic:?}: {} bytes, {details:?}",
                    data.len()
                );
                continue;
            }
            other => {
                log::debug!("MQTT event: {other:?}");
                continue;
            }
        };
        // The receiver is dropped when the cycle ends; nothing to do then.
        let _ = events.send(event);
    }
    warn!("MQTT event loop ended");
}

/// The event loop's side of an install: the image topic of the current
/// command, and the image being written.
#[derive(Default)]
struct Install {
    image: Option<String>,
    download: Option<Download>,
    /// Downloads of `image` started on this connection.
    downloads: u32,
}

impl Install {
    /// Returns whether a message is a chunk of the image. Only an image's
    /// first chunk has the topic.
    fn receives(&self, topic: Option<&str>) -> bool {
        match topic {
            Some(topic) => self.image.as_deref() == Some(topic),
            None => self.download.is_some(),
        }
    }

    /// Writes a chunk of the image, and returns the event for [`Mqtt`], if
    /// any. A `first` chunk starts the image over: the broker redelivers it
    /// from the start after a reconnect.
    fn receive(&mut self, first: bool, data: &[u8], details: Details) -> Option<Event> {
        if first {
            self.download = None;
        }
        let size = match details {
            Details::Complete => data.len(),
            Details::InitialChunk(chunk) => chunk.total_data_size,
            Details::SubsequentChunk(_) => 0,
        };
        let result = if self.download.is_none() {
            // An empty retained message: the image was cleared.
            if data.is_empty() {
                return None;
            }
            if self.downloads == MAX_IMAGE_DOWNLOADS {
                self.image = None;
                return Some(Event::Installed(Err(format!(
                    "The connection dropped during {MAX_IMAGE_DOWNLOADS} downloads of the image"
                ))));
            }
            self.downloads += 1;
            match Download::start(size, data) {
                Ok(None) => Err(anyhow::anyhow!("The board already runs this image")),
                Ok(Some(download)) => {
                    self.download = Some(download);
                    self.write(data)
                }
                Err(e) => Err(e),
            }
        } else {
            self.write(data)
        };
        match result {
            Ok(false) => Some(Event::Progress(
                self.download.as_ref().map_or(0, Download::percentage),
            )),
            Ok(true) => {
                let finished = self.download.take().map(Download::finish);
                self.image = None;
                Some(Event::Installed(
                    finished.unwrap_or(Ok(())).map_err(|e| format!("{e:#}")),
                ))
            }
            Err(e) => {
                self.download = None;
                self.image = None;
                Some(Event::Installed(Err(format!("{e:#}"))))
            }
        }
    }

    fn write(&mut self, data: &[u8]) -> anyhow::Result<bool> {
        match &mut self.download {
            Some(download) => download.write(data),
            None => Ok(false),
        }
    }
}
