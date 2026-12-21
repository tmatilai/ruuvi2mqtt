//! The MQTT client and its event loop, the status topic and its last will.

use std::time::Duration;

use std::fmt::Debug;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use rumqttc::tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use rumqttc::tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rumqttc::tokio_rustls::rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use rumqttc::{
    AsyncClient, ClientError, ConnectReturnCode, Event as MqttEvent, EventLoop as MqttEventLoop,
    Incoming, LastWill, MqttOptions, QoS, TlsConfiguration, Transport,
};
use serde::Serialize;
use tokio::sync::watch;
use tokio::time::sleep;

use crate::Event::{self, MqttConnect, MqttDeviceUpdate};
use crate::EventSender;
use crate::config;
use crate::firmware;
use crate::homeassistant::SensorData;
use crate::ruuvi::BDAddr;

pub struct Mqtt {
    client: AsyncClient,
    base_topic: String,
    status_topic: String,
    diagnostics_topic: String,
    firmware_manifest: watch::Receiver<Option<String>>,
}

/// Retained on `<base_topic>/status/<client_id>`. The broker replaces it
/// with `offline` when the connection drops, as the last will.
#[derive(Debug, Serialize)]
pub struct Status {
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<&'static str>,
}

impl Status {
    pub const ONLINE: Self = Self {
        state: "online",
        version: Some(config::VERSION),
    };
    pub const OFFLINE: Self = Self {
        state: "offline",
        version: None,
    };

    fn payload(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("status serializes to JSON")
    }
}

#[derive(Clone)]
pub struct EventLoop {
    tx: EventSender,
    client: AsyncClient,
    state_topic_prefix: String,
    /// The retained manifest's topic, subscribed only with
    /// `firmware.publish_releases`.
    firmware_manifest_topic: Option<String>,
    firmware_manifest: watch::Sender<Option<String>>,
}

impl Mqtt {
    pub fn init(
        tx: EventSender,
        config: &config::Mqtt,
        firmware: &config::Firmware,
    ) -> Result<Self> {
        let (client, mqtt_eventloop) = AsyncClient::new(Self::options(config)?, 10);

        let (manifest_tx, manifest_rx) = watch::channel(None);
        let event_loop = EventLoop {
            tx,
            client: client.clone(),
            state_topic_prefix: format!("{}/", config.base_topic),
            firmware_manifest_topic: firmware
                .publish_releases
                .then(|| firmware::manifest_topic(&config.base_topic)),
            firmware_manifest: manifest_tx,
        };
        tokio::spawn(async move { event_loop.run(mqtt_eventloop).await });

        Ok(Self {
            client,
            base_topic: config.base_topic.clone(),
            status_topic: status_topic(config),
            diagnostics_topic: diagnostics_topic(config),
            firmware_manifest: manifest_rx,
        })
    }

    /// Starts publishing the firmware's releases from the manifest at `url`.
    pub fn publish_firmware_releases(&self, url: String) {
        tokio::spawn(firmware::run(
            self.client.clone(),
            self.base_topic.clone(),
            url,
            self.firmware_manifest.clone(),
        ));
    }

    /// Validates the options without connecting, for `--check-config`.
    pub fn check(config: &config::Mqtt) -> Result<()> {
        Self::options(config).map(|_| ())
    }

    fn options(config: &config::Mqtt) -> Result<MqttOptions> {
        let mut options = MqttOptions::new(&config.client_id, &config.server, config.port());
        options.set_keep_alive(Duration::from_secs(15));
        // Each limit is 1 KiB more than the largest payload, for the topic and
        // the header.
        options.set_max_packet_size(
            firmware::MAX_MANIFEST_SIZE + 1024,
            firmware::MAX_IMAGE_SIZE + 1024,
        );
        options.set_last_will(LastWill::new(
            status_topic(config),
            Status::OFFLINE.payload(),
            QoS::AtLeastOnce,
            true,
        ));
        let user = config.user.as_deref().filter(|value| !value.is_empty());
        let password = config.password.as_deref().filter(|value| !value.is_empty());
        match (user, password) {
            (Some(user), Some(password)) => {
                log::info!("MQTT login: user '{user}' with a password");
                options.set_credentials(user, password);
            }
            (Some(user), None) => {
                log::info!("MQTT login: user '{user}' without a password");
                // rumqttc leaves an empty password out of CONNECT.
                options.set_credentials(user, "");
            }
            (None, Some(_)) => bail!("MQTT username not specified"),
            (None, None) => log::info!("MQTT login: anonymous"),
        }

        if !config.tls && config.ca_file.is_some() {
            log::warn!("ca_file is set but TLS is disabled; the CA file will be ignored");
        }

        if config.tls {
            let transport = if config.tls_insecure {
                log::warn!("TLS certificate verification is disabled (tls_insecure: true)");
                let tls_config = ClientConfig::builder_with_provider(Arc::new(
                    rumqttc::tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
                ))
                .with_safe_default_protocol_versions()
                .context("Failed to set up TLS 1.2 and 1.3 with the aws-lc-rs crypto provider")?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(NoVerifier))
                .with_no_client_auth();
                Transport::Tls(TlsConfiguration::Rustls(Arc::new(tls_config)))
            } else if let Some(ca_file) = &config.ca_file {
                let ca = std::fs::read(ca_file)
                    .with_context(|| format!("Failed to read CA file: {}", ca_file.display()))?;
                Transport::Tls(TlsConfiguration::Simple {
                    ca,
                    alpn: None,
                    client_auth: None,
                })
            } else {
                let native_certs = rustls_native_certs::load_native_certs();
                for err in &native_certs.errors {
                    log::warn!("Failed to load a platform TLS certificate: {err}");
                }
                if native_certs.certs.is_empty() {
                    bail!("No platform TLS certificates found");
                }
                let mut root_cert_store = RootCertStore::empty();
                for cert in native_certs.certs {
                    root_cert_store
                        .add(cert)
                        .context("Failed to add platform TLS certificate")?;
                }
                let tls_config = ClientConfig::builder_with_provider(Arc::new(
                    rumqttc::tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
                ))
                .with_safe_default_protocol_versions()
                .context("Failed to set up TLS 1.2 and 1.3 with the aws-lc-rs crypto provider")?
                .with_root_certificates(root_cert_store)
                .with_no_client_auth();
                Transport::Tls(TlsConfiguration::Rustls(Arc::new(tls_config)))
            };
            options.set_transport(transport);
        }

        Ok(options)
    }

    pub fn publish_status(&mut self) {
        let client = self.client.clone();
        let topic = self.status_topic.clone();
        tokio::spawn(async move {
            log::debug!("Publishing: {topic} -> {:?}", Status::ONLINE);
            if let Err(err) = client
                .publish(topic, QoS::AtLeastOnce, true, Status::ONLINE.payload())
                .await
            {
                log::error!("Failed to publish status: {err}");
            }
        });
    }

    pub fn publish_discovery(&mut self, topic: String, config: &(impl Serialize + Debug)) {
        log::debug!("Publishing: {topic} -> {config:?}");
        let payload = match serde_json::to_vec(config) {
            Ok(payload) => payload,
            Err(err) => {
                log::error!("Failed to serialize discovery config: {err}");
                return;
            }
        };
        let client = self.client.clone();
        tokio::spawn(async move {
            match client.publish(topic, QoS::AtLeastOnce, true, payload).await {
                Ok(()) => log::trace!("OK!"),
                Err(err) => log::error!("Failed to publish: {err}"),
            }
        });
    }

    /// An empty retained message deletes the retained one.
    pub fn clear_retained(&mut self, topic: String) {
        let client = self.client.clone();
        tokio::spawn(async move {
            log::debug!("Clearing: {topic}");
            if let Err(err) = client
                .publish(topic, QoS::AtLeastOnce, true, Vec::new())
                .await
            {
                log::error!("Failed to clear: {err}");
            }
        });
    }

    /// Returns whether the reading was queued.
    pub fn publish_sensor_data(&mut self, data: SensorData) -> bool {
        log::debug!("Publishing: {} -> {:?}", data.topic, data);
        match serde_json::to_vec(&data) {
            Ok(payload) => self.try_publish(data.topic, payload),
            Err(err) => {
                log::error!("Failed to serialize sensor data: {err}");
                false
            }
        }
    }

    pub fn publish_diagnostics(&mut self, payload: Vec<u8>) {
        log::debug!(
            "Publishing: {} -> {}",
            self.diagnostics_topic,
            String::from_utf8_lossy(&payload)
        );
        self.try_publish(self.diagnostics_topic.clone(), payload);
    }

    /// Readings and diagnostics are periodic, so they are dropped instead of
    /// queued when the request channel is full, such as during a broker outage.
    /// Awaiting `publish()` would pile up blocked tasks and flush stale
    /// messages on reconnect.
    fn try_publish(&self, topic: String, payload: Vec<u8>) -> bool {
        match self
            .client
            .try_publish(topic, QoS::AtLeastOnce, false, payload)
        {
            Ok(()) => {
                log::trace!("OK!");
                true
            }
            Err(ClientError::TryRequest(_)) => {
                log::debug!("MQTT request queue full; dropping the message");
                false
            }
            Err(err) => {
                log::error!("Failed to publish: {err}");
                false
            }
        }
    }
}

pub fn status_topic(config: &config::Mqtt) -> String {
    format!("{}/status/{}", config.base_topic, config.client_id)
}

pub fn diagnostics_topic(config: &config::Mqtt) -> String {
    format!("{}/diagnostics/{}", config.base_topic, config.client_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials() {
        for (user, password, expected) in [
            (None, None, None),
            (Some("user"), None, Some(("user", ""))),
            (Some("user"), Some("secret"), Some(("user", "secret"))),
            (Some("user"), Some(""), Some(("user", ""))),
            (Some(""), None, None),
        ] {
            let mut config: config::Mqtt = serde_norway::from_str("server: localhost").unwrap();
            config.user = user.map(str::to_owned);
            config.password = password.map(str::to_owned);
            let login = Mqtt::options(&config).unwrap().credentials();
            assert_eq!(
                login
                    .as_ref()
                    .map(|login| (login.username.as_str(), login.password.as_str())),
                expected
            );
        }
    }

    #[test]
    fn password_requires_username() {
        for user in [None, Some("")] {
            let mut config: config::Mqtt =
                serde_norway::from_str("server: localhost\npassword: secret").unwrap();
            config.user = user.map(str::to_owned);
            assert_eq!(
                Mqtt::options(&config).unwrap_err().to_string(),
                "MQTT username not specified"
            );
        }
    }
}

#[derive(Debug)]
struct NoVerifier;

impl ServerCertVerifier for NoVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rumqttc::tokio_rustls::rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rumqttc::tokio_rustls::rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rumqttc::tokio_rustls::rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::ECDSA_NISTP521_SHA512,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::ED25519,
            SignatureScheme::ED448,
        ]
    }
}

impl EventLoop {
    pub async fn run(self, mut eventloop: MqttEventLoop) {
        log::info!("Starting MQTT event loop");
        loop {
            match eventloop.poll().await {
                Ok(event) => {
                    let e = self.clone();
                    tokio::spawn(async move {
                        log::trace!("Event: {event:?}");
                        e.on_event(event).await;
                    });
                }
                Err(err) => {
                    log::error!("Eventloop error: {err}");
                    sleep(Duration::from_secs(10)).await;
                }
            }
        }
    }

    async fn on_event(self, event: MqttEvent) {
        match event {
            MqttEvent::Incoming(Incoming::ConnAck(conn))
                if conn.code == ConnectReturnCode::Success =>
            {
                // `#` would also match the firmware images, which exceed the
                // incoming packet size limit.
                let topic = format!("{}+", self.state_topic_prefix);
                log::debug!("Subscribing to: {topic}");
                if let Err(err) = self.client.subscribe(&topic, QoS::AtMostOnce).await {
                    log::error!("Failed to subscribe: {err}");
                }
                if let Some(topic) = &self.firmware_manifest_topic {
                    // A broker that lost its retained messages sends no
                    // manifest. The version from the previous connection
                    // would then stop the instance from publishing the
                    // release again.
                    self.firmware_manifest.send_replace(None);
                    log::debug!("Subscribing to: {topic}");
                    if let Err(err) = self.client.subscribe(topic, QoS::AtLeastOnce).await {
                        log::error!("Failed to subscribe: {err}");
                    }
                }
                self.send_event(MqttConnect).await;
            }
            MqttEvent::Incoming(Incoming::Publish(msg)) => {
                if self.firmware_manifest_topic.as_ref() == Some(&msg.topic) {
                    let version = firmware::retained_version(&msg.payload);
                    log::debug!("Firmware manifest on the broker: {version:?}");
                    self.firmware_manifest.send_replace(version);
                } else if let Some(suffix) = msg.topic.strip_prefix(&self.state_topic_prefix)
                    && let Ok(bdaddr) = BDAddr::from_str_no_delim(suffix)
                {
                    self.send_event(MqttDeviceUpdate(bdaddr)).await;
                }
            }
            _ => {}
        }
    }

    async fn send_event(&self, event: Event) {
        if let Err(err) = self.tx.send(event).await {
            log::error!("Failed to send event: {err}");
        }
    }
}
