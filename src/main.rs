//! Starts the BLE listener and the MQTT client, and runs the event loop that
//! ties them together.

mod config;
mod devices;
mod diagnostics;
mod firmware;
mod homeassistant;
mod mqtt;
mod ruuvi;

use std::collections::HashSet;

use anyhow::{Result, bail};
use tokio::sync::mpsc;

use crate::config::{CliOptions, Config};
use crate::devices::{Devices, ThrottleResult};
use crate::diagnostics::Diagnostics;
use crate::homeassistant::SensorData;
use crate::mqtt::Mqtt;
use crate::ruuvi::{BDAddr, FormatFilter, RuuviListener};

type EventSender = mpsc::Sender<crate::Event>;

#[derive(Debug)]
pub enum Event {
    RuuviUpdate(ruuvi::SensorData),
    MqttDeviceUpdate(BDAddr),
    MqttConnect,
    BleStopped,
    PublishDiagnostics,
}

#[tokio::main]
async fn main() -> Result<()> {
    // rumqttc's `ca_file` TLS config uses the process-default provider, which
    // rustls can't pick once a dependency enables the rustls `ring` feature.
    let _ = rumqttc::tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();

    let options = CliOptions::read();

    init_logger(options.log_level);

    log::info!("{}", config::version_info().trim_end());
    log::debug!("{options:?}");

    let config = Config::load(&options)?;
    log::debug!("{config:?}");

    if options.check_config {
        Mqtt::check(&config.mqtt)?;
        println!("{}: OK", options.config.display());
        return Ok(());
    }

    let mut devices = Devices::new(&config.devices, config.mqtt.throttle);
    let mut formats = FormatFilter::default();
    let mut wrong_models = HashSet::new();

    let (tx, mut rx) = mpsc::channel(32);
    let mut mqtt = Mqtt::init(tx.clone(), &config.mqtt, &config.firmware)?;
    // Publishing the firmware's releases starts at the first connection,
    // because the retained manifest arrives only after that connection's
    // subscription.
    let mut firmware_url = config
        .firmware
        .publish_releases
        .then(|| config.firmware.manifest_url.clone());
    let adapter = RuuviListener::new(tx.clone()).await?.start().await?;
    let mut diagnostics = Diagnostics::new(adapter);
    tokio::spawn(diagnostics::tick(tx));

    while let Some(event) = rx.recv().await {
        use Event::{BleStopped, MqttConnect, MqttDeviceUpdate, PublishDiagnostics, RuuviUpdate};

        log::trace!("Received event: {event:?}");
        match event {
            MqttConnect => {
                log::info!("Connected to Mqtt. Publishing status and devices.");
                diagnostics.mqtt_connected();
                mqtt.publish_status();
                let instance = homeassistant::Instance::new(&config.mqtt);
                mqtt.publish_discovery(instance.topic.clone(), &instance);
                for sensor in homeassistant::InstanceSensor::all(&config.mqtt) {
                    mqtt.publish_discovery(sensor.topic.clone(), &sensor);
                }
                for device in homeassistant::Device::all(&config) {
                    mqtt.publish_discovery(device.topic.clone(), &device);
                }
                for topic in homeassistant::stale_topics(&config) {
                    mqtt.clear_retained(topic);
                }
                if let Some(url) = firmware_url.take() {
                    mqtt.publish_firmware_releases(url);
                }
            }
            MqttDeviceUpdate(bdaddr) => {
                if let Some(device) = devices.mark_published(&bdaddr) {
                    log::debug!("Updated from Mqtt: '{}' [{}]", device.name, bdaddr);
                }
            }
            RuuviUpdate(sensor) => {
                diagnostics.reading(sensor.bdaddr, sensor.rssi);
                if !formats.keep(&sensor) {
                    log::debug!("Dropped format 6 after E1: [{}]", sensor.bdaddr);
                    continue;
                }
                if let Some(device) = devices.get(&sensor.bdaddr)
                    && device.model != sensor.model()
                    && wrong_models.insert(sensor.bdaddr)
                {
                    warn_wrong_model(device, &sensor);
                }
                let result = devices.try_publish(&sensor.bdaddr);
                let device_name = devices.get(&sensor.bdaddr).map(|d| d.name.as_str());
                match result {
                    ThrottleResult::UnknownDevice => {
                        log::debug!("Unknown device: [{}]", sensor.bdaddr);
                    }
                    ThrottleResult::Throttle => {
                        diagnostics.throttled();
                        log::debug!(
                            "Throttled: '{}' [{}]",
                            device_name.unwrap_or("?"),
                            sensor.bdaddr,
                        );
                    }
                    ThrottleResult::Update => {
                        log::info!(
                            "Updating: '{}' [{}]",
                            device_name.unwrap_or("?"),
                            sensor.bdaddr,
                        );
                        let data = SensorData::new(&sensor, &config.mqtt);
                        if mqtt.publish_sensor_data(data) {
                            diagnostics.published();
                        }
                    }
                }
            }
            PublishDiagnostics => {
                mqtt.publish_diagnostics(diagnostics.take(&config.mqtt.client_id));
            }
            BleStopped => bail!("BLE scanning stopped; exiting"),
        }
    }
    Ok(())
}

fn warn_wrong_model(device: &config::Device, sensor: &ruuvi::SensorData) {
    log::warn!(
        "The `model` of '{}' [{}] doesn't match its readings: set `model: {}`",
        device.name,
        sensor.bdaddr,
        sensor.model(),
    );
}

fn init_logger(log_level: log::LevelFilter) {
    env_logger::Builder::new()
        .filter_level(log_level)
        .parse_default_env()
        .init();
}
