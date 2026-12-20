//! The reading's JSON, and the Home Assistant discovery payloads and topics.

use serde::Serialize;
use std::str;

use crate::config;
use crate::mqtt::{self, Status};
use crate::ruuvi::{self, BDAddr};

#[derive(Debug, Serialize)]
#[allow(clippy::struct_field_names)] // `device` is a key of the discovery payload
pub struct Device<'a> {
    name: &'a str,
    unique_id: String,
    state_class: &'a str,
    state_topic: String,
    json_attributes_topic: String,
    value_template: String,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    payload_info: Option<PayloadInfo>,
    #[serde(flatten)]
    device_type: DeviceType<'a>,
    device: DeviceInfo<'a>,
    #[serde(skip)]
    pub topic: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceInfo<'a> {
    name: String,
    identifiers: Vec<String>,
    manufacturer: &'a str,
}

/// The instance as a device, with its status as a connectivity sensor.
#[derive(Debug, Serialize)]
pub struct Instance<'a> {
    name: &'a str,
    unique_id: String,
    device_class: &'a str,
    state_topic: String,
    value_template: &'a str,
    payload_on: &'a str,
    payload_off: &'a str,
    entity_category: &'a str,
    device: InstanceInfo<'a>,
    #[serde(skip)]
    pub topic: String,
}

/// A sensor of the instance, from its diagnostics.
#[derive(Debug, Serialize)]
pub struct InstanceSensor<'a> {
    name: &'a str,
    unique_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state_class: Option<&'a str>,
    state_topic: String,
    value_template: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    json_attributes_topic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    json_attributes_template: Option<&'a str>,
    availability_topic: String,
    availability_template: &'a str,
    #[serde(flatten)]
    device_type: DeviceType<'a>,
    device: InstanceInfo<'a>,
    #[serde(skip)]
    pub topic: String,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct InstanceInfo<'a> {
    name: &'a str,
    identifiers: [&'a str; 1],
    model: &'a str,
    sw_version: &'a str,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct DeviceType<'a> {
    #[serde(skip)]
    pub component: &'a str,
    #[serde(skip)]
    pub name: &'a str,
    /// The reading's key, also used in the topic and `unique_id`.
    #[serde(skip)]
    pub key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_class: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_of_measurement: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_category: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled_by_default: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct SensorData {
    #[serde(skip)]
    pub topic: String,
    humidity: Option<f32>,
    pressure: Option<f32>,
    temperature: Option<f32>,
    battery: Option<f32>,
    battery_low: Option<bool>,
    tx_power: Option<i8>,
    // Ruuvi Air values. Left out when missing, so a tag's reading has no
    // Air keys.
    #[serde(skip_serializing_if = "Option::is_none")]
    co2: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pm1: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pm2_5: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pm4: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pm10: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    voc: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nox: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    luminosity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    iaqs: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    calibrating: Option<bool>,
    /// MQTT client ID, so a reading can be traced to the instance that sent it.
    publisher: String,
}

#[derive(Debug, Serialize)]
pub struct PayloadInfo {
    payload_on: bool,
    payload_off: bool,
}

impl<'a> Device<'a> {
    pub fn all(config: &config::Config) -> Vec<Device<'a>> {
        let mut devices = Vec::new();

        for (bdaddr, device) in &config.devices {
            let id = bdaddr.to_string_no_delim();

            for device_type in DeviceType::for_model(device.model) {
                let state_topic = format!("{}/{}", config.mqtt.base_topic, id);
                let key = device_type.key;
                devices.push(Self {
                    name: device_type.name,
                    unique_id: format!("ruuvi_{id}_{key}"),
                    state_class: "measurement",
                    state_topic: state_topic.clone(),
                    json_attributes_topic: state_topic,
                    value_template: format!("{{{{ value_json.{key} }}}}"),
                    payload_info: PayloadInfo::from(device_type),
                    device_type: *device_type,
                    device: DeviceInfo::new(device.name.clone(), *bdaddr),
                    topic: discovery_topic(device_type, &id),
                });
            }
        }
        devices
    }
}

impl<'a> Instance<'a> {
    pub fn new(config: &'a config::Mqtt) -> Self {
        let id = topic_id(&config.client_id);
        Self {
            name: "Status",
            unique_id: format!("{id}_status"),
            device_class: "connectivity",
            state_topic: mqtt::status_topic(config),
            value_template: "{{ value_json.state }}",
            payload_on: Status::ONLINE.state,
            payload_off: Status::OFFLINE.state,
            entity_category: "diagnostic",
            device: InstanceInfo::new(config),
            topic: format!("homeassistant/binary_sensor/{id}/status/config"),
        }
    }
}

impl<'a> InstanceSensor<'a> {
    pub fn all(config: &'a config::Mqtt) -> Vec<Self> {
        let mut sensors: Vec<Self> = INSTANCE_SENSORS
            .iter()
            .map(|&(device_type, state_class)| Self::new(config, device_type, state_class))
            .collect();
        sensors.push(Self {
            value_template: "{{ value_json.tags | count }}".into(),
            json_attributes_topic: Some(mqtt::diagnostics_topic(config)),
            json_attributes_template: Some("{{ value_json.tags | tojson }}"),
            ..Self::new(config, TAGS_HEARD, Some("measurement"))
        });
        sensors
    }

    fn new(
        config: &'a config::Mqtt,
        device_type: DeviceType<'a>,
        state_class: Option<&'a str>,
    ) -> Self {
        let id = topic_id(&config.client_id);
        let key = device_type.key;
        Self {
            name: device_type.name,
            unique_id: format!("{id}_{key}"),
            state_class,
            state_topic: mqtt::diagnostics_topic(config),
            value_template: format!("{{{{ value_json.{key} }}}}"),
            json_attributes_topic: None,
            json_attributes_template: None,
            availability_topic: mqtt::status_topic(config),
            availability_template: "{{ value_json.state }}",
            device_type,
            device: InstanceInfo::new(config),
            topic: format!("homeassistant/sensor/{id}/{key}/config"),
        }
    }
}

impl<'a> InstanceInfo<'a> {
    fn new(config: &'a config::Mqtt) -> Self {
        Self {
            name: &config.client_id,
            identifiers: [&config.client_id],
            model: "ruuvi2mqtt",
            sw_version: config::VERSION,
        }
    }
}

/// A discovery topic's IDs allow only ASCII letters, digits, `_` and `-`.
fn topic_id(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-' => c,
            _ => '_',
        })
        .collect()
}

// TODO(2.0): Remove the retired entities and their part of `stale_topics`.

// The Air has no light sensor.
static RETIRED_TYPES: [DeviceType; 1] = [DeviceType::sensor("Illuminance", "luminosity")];

/// The instance's retired sensors.
const RETIRED_INSTANCE_SENSORS: [&str; 1] = ["readings_throttled"];

/// The discovery topics of retired entities and of entities only the other
/// models have. Their retained configs stay in Home Assistant until cleared.
pub fn stale_topics(config: &config::Config) -> Vec<String> {
    let instance = topic_id(&config.mqtt.client_id);
    let mut topics: Vec<String> = RETIRED_INSTANCE_SENSORS
        .iter()
        .map(|key| format!("homeassistant/sensor/{instance}/{key}/config"))
        .collect();
    for (bdaddr, device) in &config.devices {
        let id = bdaddr.to_string_no_delim();
        for device_type in &RETIRED_TYPES {
            topics.push(discovery_topic(device_type, &id));
        }
        let current = DeviceType::for_model(device.model);
        for model in config::Model::ALL
            .into_iter()
            .filter(|&m| m != device.model)
        {
            for device_type in DeviceType::for_model(model) {
                if !current
                    .iter()
                    .any(|t| t.component == device_type.component && t.key == device_type.key)
                {
                    topics.push(discovery_topic(device_type, &id));
                }
            }
        }
    }
    topics
}

fn discovery_topic(device_type: &DeviceType, id: &str) -> String {
    format!(
        "homeassistant/{}/ruuvi_{id}/{}/config",
        device_type.component, device_type.key
    )
}

impl SensorData {
    pub fn new(data: &ruuvi::SensorData, config: &config::Mqtt) -> Self {
        Self {
            topic: format!("{}/{}", config.base_topic, data.bdaddr.to_string_no_delim()),
            humidity: data.humidity(),
            pressure: data.pressure(),
            temperature: data.temperature(),
            battery: data.battery(),
            battery_low: data.battery_low(),
            tx_power: data.tx_power(),
            co2: data.co2(),
            pm1: data.pm1(),
            pm2_5: data.pm2_5(),
            pm4: data.pm4(),
            pm10: data.pm10(),
            voc: data.voc(),
            nox: data.nox(),
            luminosity: data.luminosity(),
            iaqs: data.iaqs(),
            calibrating: data.calibrating(),
            publisher: config.client_id.clone(),
        }
    }
}

impl DeviceInfo<'_> {
    pub fn new(name: String, bdaddr: BDAddr) -> Self {
        Self {
            name,
            identifiers: vec![bdaddr.to_string()],
            manufacturer: "Ruuvi",
        }
    }
}

impl DeviceType<'static> {
    pub fn for_model(model: config::Model) -> &'static [Self] {
        match model {
            config::Model::Tag => &TAG_TYPES,
            config::Model::Air => &AIR_TYPES,
        }
    }

    const fn sensor(name: &'static str, key: &'static str) -> Self {
        Self {
            component: "sensor",
            name,
            key,
            device_class: None,
            unit_of_measurement: None,
            entity_category: None,
            icon: None,
            enabled_by_default: None,
        }
    }

    const fn binary_sensor(name: &'static str, key: &'static str) -> Self {
        Self {
            component: "binary_sensor",
            ..Self::sensor(name, key)
        }
    }

    const fn class(self, device_class: &'static str) -> Self {
        Self {
            device_class: Some(device_class),
            ..self
        }
    }

    const fn unit(self, unit: &'static str) -> Self {
        Self {
            unit_of_measurement: Some(unit),
            ..self
        }
    }

    const fn diagnostic(self) -> Self {
        Self {
            entity_category: Some("diagnostic"),
            ..self
        }
    }

    const fn icon(self, icon: &'static str) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    const fn disabled(self) -> Self {
        Self {
            enabled_by_default: Some(false),
            ..self
        }
    }
}

/// The instance's sensors, each a diagnostics field, with its state class.
/// The instance is a bridge, so its entities are diagnostic.
const INSTANCE_SENSORS: [(DeviceType, Option<&str>); 4] = [
    (DeviceType::sensor("Adapter", "adapter").diagnostic(), None),
    (
        DeviceType::sensor("MQTT reconnects", "mqtt_reconnects").diagnostic(),
        Some("total_increasing"),
    ),
    (
        DeviceType::sensor("Uptime", "uptime_s")
            .class("duration")
            .unit("s")
            .diagnostic(),
        None,
    ),
    (
        DeviceType::sensor("Readings published", "readings_published")
            .diagnostic()
            .disabled(),
        Some("measurement"),
    ),
];

/// The tags heard in the last minute.
const TAGS_HEARD: DeviceType = DeviceType::sensor("Tags heard", "tags")
    .diagnostic()
    .icon("mdi:bluetooth");

const TEMPERATURE: DeviceType = DeviceType::sensor("Temperature", "temperature")
    .class("temperature")
    .unit("°C");
const HUMIDITY: DeviceType = DeviceType::sensor("Humidity", "humidity")
    .class("humidity")
    .unit("%");
const PRESSURE: DeviceType = DeviceType::sensor("Pressure", "pressure")
    .class("pressure")
    .unit("hPa");

static TAG_TYPES: [DeviceType; 6] = [
    TEMPERATURE,
    HUMIDITY,
    PRESSURE,
    DeviceType::sensor("Battery", "battery")
        .unit("V")
        .diagnostic()
        .icon("mdi:battery"),
    DeviceType::binary_sensor("Battery Low", "battery_low")
        .class("battery")
        .diagnostic(),
    DeviceType::sensor("TX Power", "tx_power")
        .unit("dBm")
        .diagnostic()
        .icon("mdi:signal"),
];

// An Air has no battery and no TX power.
static AIR_TYPES: [DeviceType; 12] = [
    TEMPERATURE,
    HUMIDITY,
    PRESSURE,
    DeviceType::sensor("CO2", "co2")
        .class("carbon_dioxide")
        .unit("ppm"),
    DeviceType::sensor("PM1", "pm1").class("pm1").unit("µg/m³"),
    DeviceType::sensor("PM2.5", "pm2_5")
        .class("pm25")
        .unit("µg/m³"),
    DeviceType::sensor("PM4", "pm4").class("pm4").unit("µg/m³"),
    DeviceType::sensor("PM10", "pm10")
        .class("pm10")
        .unit("µg/m³"),
    // Sensirion's VOC and NOx indexes have no unit, so no device class fits.
    DeviceType::sensor("VOC", "voc").icon("mdi:air-filter"),
    DeviceType::sensor("NOx", "nox").icon("mdi:molecule"),
    // Not the aqi device class: a higher AQI is worse, a higher score better.
    DeviceType::sensor("Indoor Air Quality Score", "iaqs").icon("mdi:gauge"),
    // The air quality values may be off while the sensors calibrate.
    DeviceType::binary_sensor("Calibrating", "calibrating")
        .diagnostic()
        .icon("mdi:progress-wrench"),
];

impl PayloadInfo {
    pub fn from(device_type: &DeviceType) -> Option<Self> {
        match device_type.component {
            "binary_sensor" => Some(Self {
                payload_on: true,
                payload_off: false,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use ruuvi_sensor_protocol::SensorValues;
    use tokio::time::Duration;

    use super::*;

    fn mqtt() -> config::Mqtt {
        config::Mqtt {
            server: String::from("localhost"),
            port: None,
            tls: false,
            tls_insecure: false,
            ca_file: None,
            user: None,
            password: None,
            client_id: String::from("test"),
            base_topic: String::from("ruuvi2mqtt"),
            throttle: Duration::from_mins(1),
        }
    }

    fn reading(payload: &[u8]) -> String {
        let config = mqtt();
        let values = SensorValues::from_manufacturer_specific_data(0x0499, payload).unwrap();
        let data = ruuvi::SensorData::new(BDAddr::from([0u8; 6]), payload, None, values);
        serde_json::to_string(&SensorData::new(&data, &config)).unwrap()
    }

    // Test vectors from the Ruuvi data format 5 and 6 specifications.
    #[test]
    fn tag_reading_has_no_air_quality_keys() {
        #[rustfmt::skip]
        let json = reading(&[
            0x05, 0x12, 0xFC, 0x53, 0x94, 0xC3, 0x7C, 0x00, 0x04, 0xFF, 0xFC, 0x04, 0x0C, 0xAC,
            0x36, 0x42, 0x00, 0xCD, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ]);
        assert_eq!(
            json,
            r#"{"humidity":53.49,"pressure":1000.44,"temperature":24.3,"battery":2.977,"battery_low":false,"tx_power":4,"publisher":"test"}"#
        );
    }

    #[test]
    fn air_reading_has_air_quality_keys() {
        #[rustfmt::skip]
        let json = reading(&[
            0x06, 0x17, 0x0C, 0x56, 0x68, 0xC7, 0x9E, 0x00, 0x70, 0x00, 0xC9, 0x05, 0x01, 0xD9,
            0x00, 0xCD, 0x00, 0x4C, 0x88, 0x4F,
        ]);
        assert_eq!(
            json,
            r#"{"humidity":55.3,"pressure":1011.02,"temperature":29.5,"battery":null,"battery_low":null,"tx_power":null,"co2":201,"pm2_5":11.2,"voc":10,"nox":2,"luminosity":13026.67,"iaqs":81,"calibrating":false,"publisher":"test"}"#
        );
    }

    /// A config with one device.
    fn config(model: config::Model) -> config::Config {
        let device = config::Device {
            name: String::from("Office"),
            model,
        };
        config::Config {
            mqtt: mqtt(),
            firmware: config::Firmware::default(),
            devices: [(BDAddr::from([0xaa, 0x12, 0xbb, 0x34, 0xcc, 0x56]), device)].into(),
        }
    }

    /// The discovery topics and payloads for one device.
    fn discovery(model: config::Model) -> Vec<(String, String)> {
        Device::all(&config(model))
            .into_iter()
            .map(|d| (d.topic.clone(), serde_json::to_string(&d).unwrap()))
            .collect()
    }

    fn topics(discovery: &[(String, String)]) -> Vec<&str> {
        discovery
            .iter()
            .map(|(topic, _)| {
                topic
                    .strip_prefix("homeassistant/")
                    .and_then(|t| t.strip_suffix("/config"))
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn tag_discovery() {
        let discovery = discovery(config::Model::Tag);
        assert_eq!(
            topics(&discovery),
            [
                "sensor/ruuvi_aa12bb34cc56/temperature",
                "sensor/ruuvi_aa12bb34cc56/humidity",
                "sensor/ruuvi_aa12bb34cc56/pressure",
                "sensor/ruuvi_aa12bb34cc56/battery",
                "binary_sensor/ruuvi_aa12bb34cc56/battery_low",
                "sensor/ruuvi_aa12bb34cc56/tx_power",
            ]
        );
        assert_eq!(
            discovery[4].1,
            r#"{"name":"Battery Low","unique_id":"ruuvi_aa12bb34cc56_battery_low","state_class":"measurement","state_topic":"ruuvi2mqtt/aa12bb34cc56","json_attributes_topic":"ruuvi2mqtt/aa12bb34cc56","value_template":"{{ value_json.battery_low }}","payload_on":true,"payload_off":false,"device_class":"battery","entity_category":"diagnostic","device":{"name":"Office","identifiers":["AA:12:BB:34:CC:56"],"manufacturer":"Ruuvi"}}"#
        );
    }

    #[test]
    fn instance_discovery() {
        let mut config = mqtt();
        config.client_id = String::from("ruuvi2mqtt_Mac.home");
        let instance = Instance::new(&config);
        assert_eq!(
            instance.topic,
            "homeassistant/binary_sensor/ruuvi2mqtt_Mac_home/status/config"
        );
        assert_eq!(
            serde_json::to_string(&instance).unwrap(),
            format!(
                r#"{{"name":"Status","unique_id":"ruuvi2mqtt_Mac_home_status","device_class":"connectivity","state_topic":"ruuvi2mqtt/status/ruuvi2mqtt_Mac.home","value_template":"{{{{ value_json.state }}}}","payload_on":"online","payload_off":"offline","entity_category":"diagnostic","device":{{"name":"ruuvi2mqtt_Mac.home","identifiers":["ruuvi2mqtt_Mac.home"],"model":"ruuvi2mqtt","sw_version":"{}"}}}}"#,
                config::VERSION
            )
        );
    }

    #[test]
    fn instance_sensors() {
        let mut config = mqtt();
        config.client_id = String::from("ruuvi2mqtt_Mac.home");
        let sensors = InstanceSensor::all(&config);
        assert_eq!(
            sensors.iter().map(|s| s.topic.as_str()).collect::<Vec<_>>(),
            [
                "homeassistant/sensor/ruuvi2mqtt_Mac_home/adapter/config",
                "homeassistant/sensor/ruuvi2mqtt_Mac_home/mqtt_reconnects/config",
                "homeassistant/sensor/ruuvi2mqtt_Mac_home/uptime_s/config",
                "homeassistant/sensor/ruuvi2mqtt_Mac_home/readings_published/config",
                "homeassistant/sensor/ruuvi2mqtt_Mac_home/tags/config",
            ]
        );
        assert_eq!(
            serde_json::to_string(&sensors[2]).unwrap(),
            format!(
                r#"{{"name":"Uptime","unique_id":"ruuvi2mqtt_Mac_home_uptime_s","state_topic":"ruuvi2mqtt/diagnostics/ruuvi2mqtt_Mac.home","value_template":"{{{{ value_json.uptime_s }}}}","availability_topic":"ruuvi2mqtt/status/ruuvi2mqtt_Mac.home","availability_template":"{{{{ value_json.state }}}}","device_class":"duration","unit_of_measurement":"s","entity_category":"diagnostic","device":{{"name":"ruuvi2mqtt_Mac.home","identifiers":["ruuvi2mqtt_Mac.home"],"model":"ruuvi2mqtt","sw_version":"{}"}}}}"#,
                config::VERSION
            )
        );
        assert_eq!(
            serde_json::to_string(&sensors[3]).unwrap(),
            format!(
                r#"{{"name":"Readings published","unique_id":"ruuvi2mqtt_Mac_home_readings_published","state_class":"measurement","state_topic":"ruuvi2mqtt/diagnostics/ruuvi2mqtt_Mac.home","value_template":"{{{{ value_json.readings_published }}}}","availability_topic":"ruuvi2mqtt/status/ruuvi2mqtt_Mac.home","availability_template":"{{{{ value_json.state }}}}","entity_category":"diagnostic","enabled_by_default":false,"device":{{"name":"ruuvi2mqtt_Mac.home","identifiers":["ruuvi2mqtt_Mac.home"],"model":"ruuvi2mqtt","sw_version":"{}"}}}}"#,
                config::VERSION
            )
        );
        assert_eq!(
            serde_json::to_string(&sensors[4]).unwrap(),
            format!(
                r#"{{"name":"Tags heard","unique_id":"ruuvi2mqtt_Mac_home_tags","state_class":"measurement","state_topic":"ruuvi2mqtt/diagnostics/ruuvi2mqtt_Mac.home","value_template":"{{{{ value_json.tags | count }}}}","json_attributes_topic":"ruuvi2mqtt/diagnostics/ruuvi2mqtt_Mac.home","json_attributes_template":"{{{{ value_json.tags | tojson }}}}","availability_topic":"ruuvi2mqtt/status/ruuvi2mqtt_Mac.home","availability_template":"{{{{ value_json.state }}}}","entity_category":"diagnostic","icon":"mdi:bluetooth","device":{{"name":"ruuvi2mqtt_Mac.home","identifiers":["ruuvi2mqtt_Mac.home"],"model":"ruuvi2mqtt","sw_version":"{}"}}}}"#,
                config::VERSION
            )
        );
    }

    #[test]
    fn stale_topics_are_the_retired_and_other_models() {
        assert_eq!(
            stale_topics(&config(config::Model::Air)),
            [
                "homeassistant/sensor/test/readings_throttled/config",
                "homeassistant/sensor/ruuvi_aa12bb34cc56/luminosity/config",
                "homeassistant/sensor/ruuvi_aa12bb34cc56/battery/config",
                "homeassistant/binary_sensor/ruuvi_aa12bb34cc56/battery_low/config",
                "homeassistant/sensor/ruuvi_aa12bb34cc56/tx_power/config",
            ]
        );
        let tag = stale_topics(&config(config::Model::Tag));
        assert_eq!(tag.len(), 11);
        assert_eq!(
            tag.last().unwrap(),
            "homeassistant/binary_sensor/ruuvi_aa12bb34cc56/calibrating/config"
        );
    }

    #[test]
    fn air_discovery() {
        let discovery = discovery(config::Model::Air);
        assert_eq!(
            topics(&discovery),
            [
                "sensor/ruuvi_aa12bb34cc56/temperature",
                "sensor/ruuvi_aa12bb34cc56/humidity",
                "sensor/ruuvi_aa12bb34cc56/pressure",
                "sensor/ruuvi_aa12bb34cc56/co2",
                "sensor/ruuvi_aa12bb34cc56/pm1",
                "sensor/ruuvi_aa12bb34cc56/pm2_5",
                "sensor/ruuvi_aa12bb34cc56/pm4",
                "sensor/ruuvi_aa12bb34cc56/pm10",
                "sensor/ruuvi_aa12bb34cc56/voc",
                "sensor/ruuvi_aa12bb34cc56/nox",
                "sensor/ruuvi_aa12bb34cc56/iaqs",
                "binary_sensor/ruuvi_aa12bb34cc56/calibrating",
            ]
        );
        assert_eq!(
            discovery[5].1,
            r#"{"name":"PM2.5","unique_id":"ruuvi_aa12bb34cc56_pm2_5","state_class":"measurement","state_topic":"ruuvi2mqtt/aa12bb34cc56","json_attributes_topic":"ruuvi2mqtt/aa12bb34cc56","value_template":"{{ value_json.pm2_5 }}","device_class":"pm25","unit_of_measurement":"µg/m³","device":{"name":"Office","identifiers":["AA:12:BB:34:CC:56"],"manufacturer":"Ruuvi"}}"#
        );
    }
}
