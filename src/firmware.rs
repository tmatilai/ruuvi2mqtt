//! Publishes the ESP32 firmware's releases to the broker, retained.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use rumqttc::{AsyncClient, QoS};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use tokio::time::sleep;

const CHECK_INTERVAL: Duration = Duration::from_hours(6);
const RETRY_INTERVAL: Duration = Duration::from_mins(30);
/// The broker sends the retained manifest right after the subscription. A
/// release fetched before it arrives would be published again.
const RETAINED_WAIT: Duration = Duration::from_secs(10);
const HTTP_TIMEOUT: Duration = Duration::from_mins(2);

/// The instance's incoming MQTT packets fit a retained manifest of this size.
/// A larger retained manifest makes the instance disconnect at every connect.
pub const MAX_MANIFEST_SIZE: usize = 64 * 1024;
/// Twice an app partition in the firmware's `partitions.csv`, so that the
/// images of a later release with larger app partitions still fit.
pub const MAX_IMAGE_SIZE: usize = 4 * 1024 * 1024;

/// `esp32-manifest.json` of a release, which `script/release` writes. Only the
/// fields that the instance reads.
#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    chips: BTreeMap<String, Chip>,
}

#[derive(Debug, Deserialize)]
struct Chip {
    image: File,
}

#[derive(Debug, Deserialize)]
struct File {
    name: String,
    size: usize,
    sha256: String,
}

impl File {
    fn check(&self, data: &[u8]) -> Result<()> {
        ensure!(
            data.len() == self.size,
            "{} has {} bytes, but the manifest says {}",
            self.name,
            data.len(),
            self.size
        );
        let sha256 = hex(&Sha256::digest(data));
        ensure!(
            sha256.eq_ignore_ascii_case(&self.sha256),
            "{} has the SHA-256 {sha256}, but the manifest says {}",
            self.name,
            self.sha256
        );
        Ok(())
    }
}

pub fn manifest_topic(base_topic: &str) -> String {
    format!("{base_topic}/firmware/manifest")
}

fn image_topic(base_topic: &str, chip: &str) -> String {
    format!("{base_topic}/firmware/{chip}")
}

/// Returns the version of a retained manifest, or `None` for an empty or
/// invalid one.
pub fn retained_version(payload: &[u8]) -> Option<String> {
    serde_json::from_slice::<Manifest>(payload)
        .ok()
        .map(|manifest| manifest.version)
}

/// Publishes the release of the manifest at `url` when its version differs
/// from `retained`, the retained manifest's version.
pub async fn run(
    client: AsyncClient,
    base_topic: String,
    url: String,
    retained: watch::Receiver<Option<String>>,
) {
    sleep(RETAINED_WAIT).await;
    loop {
        let wait = match publish_release(&client, &base_topic, &url, &retained).await {
            Ok(()) => CHECK_INTERVAL,
            Err(err) => {
                log::error!("Failed to publish the firmware release: {err:#}");
                RETRY_INTERVAL
            }
        };
        sleep(wait).await;
    }
}

async fn publish_release(
    client: &AsyncClient,
    base_topic: &str,
    url: &str,
    retained: &watch::Receiver<Option<String>>,
) -> Result<()> {
    let manifest_data = fetch(url.to_owned(), MAX_MANIFEST_SIZE).await?;
    let manifest: Manifest =
        serde_json::from_slice(&manifest_data).with_context(|| format!("Invalid {url}"))?;
    if retained.borrow().as_deref() == Some(manifest.version.as_str()) {
        log::debug!("The broker has firmware {}", manifest.version);
        return Ok(());
    }

    // All the images are checked before any is published, so that the
    // broker never has a release with some images missing.
    let mut images = Vec::new();
    for (chip, Chip { image }) in &manifest.chips {
        check_chip(chip)?;
        let image_url = sibling_url(url, &image.name)?;
        let data = fetch(image_url, MAX_IMAGE_SIZE).await?;
        image.check(&data)?;
        images.push((image_topic(base_topic, chip), data));
    }

    log::info!("Publishing firmware {}", manifest.version);
    // rumqttc sends the messages in this order, so the manifest comes after
    // its images.
    for (topic, data) in images {
        log::debug!("Publishing: {topic} <- {} bytes", data.len());
        client.publish(topic, QoS::AtLeastOnce, true, data).await?;
    }
    client
        .publish(
            manifest_topic(base_topic),
            QoS::AtLeastOnce,
            true,
            manifest_data,
        )
        .await?;
    Ok(())
}

/// Checks that the chip name can be a topic level in `<base_topic>/firmware/`:
/// not `manifest`, `board` or `install`, and no MQTT wildcards.
fn check_chip(chip: &str) -> Result<()> {
    if !chip.starts_with("esp32")
        || !chip
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        bail!(
            "Invalid chip in the manifest: {chip:?}: must be esp32 and lowercase letters or digits"
        );
    }
    Ok(())
}

/// Returns the URL of `name` in the manifest URL's directory.
fn sibling_url(url: &str, name: &str) -> Result<String> {
    if name.is_empty()
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        bail!(
            "Invalid file name in the manifest: {name:?}: must be letters, digits, '.', '_' or '-', and not start with '.'"
        );
    }
    let (dir, _) = url
        .rsplit_once('/')
        .with_context(|| format!("No '/' in the manifest URL {url}"))?;
    Ok(format!("{dir}/{name}"))
}

async fn fetch(url: String, limit: usize) -> Result<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        log::debug!("Fetching {url}");
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .user_agent(concat!("ruuvi2mqtt/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        agent
            .get(&url)
            .call()
            .and_then(|mut response| {
                response
                    .body_mut()
                    .with_config()
                    .limit(limit as u64)
                    .read_to_vec()
            })
            .with_context(|| format!("Failed to fetch {url}"))
    })
    .await?
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"{
        "version": "1.10.0",
        "release": "https://example.com/releases/tag/v1.10.0",
        "chips": {
            "esp32c6": {
                "image": {
                    "name": "ruuvi2mqtt-esp32-esp32c6.bin",
                    "size": 3,
                    "sha256": "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
                },
                "bootloader": {
                    "name": "ruuvi2mqtt-esp32-esp32c6-bootloader.bin",
                    "size": 1,
                    "sha256": "00",
                    "offset": 0
                },
                "partitions": { "ota_0": { "offset": 131072, "size": 2031616 } }
            }
        }
    }"#;

    #[test]
    fn manifest() {
        let manifest: Manifest = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(manifest.version, "1.10.0");
        let image = &manifest.chips["esp32c6"].image;
        assert_eq!(image.name, "ruuvi2mqtt-esp32-esp32c6.bin");
        image.check(b"abc").unwrap();
        assert_eq!(
            image.check(b"xyz").unwrap_err().to_string(),
            format!(
                "ruuvi2mqtt-esp32-esp32c6.bin has the SHA-256 {}, but the manifest says {}",
                hex(&Sha256::digest(b"xyz")),
                image.sha256
            )
        );
        assert_eq!(
            image.check(b"abcd").unwrap_err().to_string(),
            "ruuvi2mqtt-esp32-esp32c6.bin has 4 bytes, but the manifest says 3"
        );
    }

    #[test]
    fn retained() {
        assert_eq!(
            retained_version(MANIFEST.as_bytes()).as_deref(),
            Some("1.10.0")
        );
        assert_eq!(retained_version(b""), None);
        assert_eq!(retained_version(b"{\"version\":1}"), None);
    }

    #[test]
    fn topics() {
        assert_eq!(manifest_topic("ruuvi"), "ruuvi/firmware/manifest");
        assert_eq!(image_topic("ruuvi", "esp32c6"), "ruuvi/firmware/esp32c6");
    }

    #[test]
    fn chips() {
        for chip in ["esp32", "esp32c6", "esp32s3"] {
            check_chip(chip).unwrap();
        }
        for chip in [
            "", "manifest", "board", "install", "esp32/c6", "esp32+", "esp32#", "ESP32C6",
        ] {
            assert!(check_chip(chip).is_err(), "{chip}");
        }
    }

    #[test]
    fn sibling_urls() {
        assert_eq!(
            sibling_url(
                "https://example.com/releases/latest/download/esp32-manifest.json",
                "ruuvi2mqtt-esp32-esp32c6.bin"
            )
            .unwrap(),
            "https://example.com/releases/latest/download/ruuvi2mqtt-esp32-esp32c6.bin"
        );
        for name in ["", ".bin", "../x.bin", "a/b.bin", "a?b", "a b"] {
            assert!(
                sibling_url("https://example.com/m.json", name).is_err(),
                "{name}"
            );
        }
        assert!(sibling_url("manifest.json", "a.bin").is_err());
    }

    #[test]
    fn hex_digits() {
        assert_eq!(hex(&[0x00, 0x0f, 0xab]), "000fab");
    }
}
