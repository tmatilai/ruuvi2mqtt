//! The OTA updates' MQTT topics and payloads, shared by the firmware and the
//! host tool.

use serde::Deserialize;
use serde_json::{json, Value};

/// The SHA-256 of the project's public signing key, from the `key` of a
/// signature block, as `espsecure digest-sbv2-public-key` prints it.
pub const RELEASE_KEY_DIGEST: [u8; 32] = [
    0xfd, 0x46, 0x88, 0x4f, 0x04, 0x96, 0x1d, 0xf9, 0x03, 0xfa, 0x33, 0x37, 0xe7, 0x79, 0x58, 0xb8,
    0x72, 0x3f, 0x9e, 0x1c, 0x14, 0x6d, 0x11, 0x30, 0x01, 0xea, 0x49, 0x2c, 0xe1, 0xa0, 0x02, 0xd3,
];

/// Returns the topic of the retained install command for the board with
/// `client_id`.
#[must_use]
pub fn install_topic(base_topic: &str, client_id: &str) -> String {
    format!("{base_topic}/firmware/install/{client_id}")
}

/// Returns the topic of the retained image that `make ota` publishes for the
/// board with `client_id`.
#[must_use]
pub fn image_topic(base_topic: &str, client_id: &str) -> String {
    format!("{base_topic}/firmware/board/{client_id}")
}

/// Returns the topic of the app's release image for `chip`.
#[must_use]
pub fn release_image_topic(base_topic: &str, chip: &str) -> String {
    format!("{base_topic}/firmware/{chip}")
}

/// Returns the topic of the app's release manifest.
#[must_use]
pub fn manifest_topic(base_topic: &str) -> String {
    format!("{base_topic}/firmware/manifest")
}

/// Returns the `update` entity's state topic for the board with `client_id`.
#[must_use]
pub fn state_topic(base_topic: &str, client_id: &str) -> String {
    format!("{base_topic}/firmware/state/{client_id}")
}

/// Returns `BUILD_VERSION` as a semantic version, with the commit as build
/// metadata: `1.10.0+abc1234`. Home Assistant can't parse `1.10.0 (abc1234)`,
/// and ignores build metadata.
#[must_use]
pub fn installed_version(build_version: &str) -> String {
    match build_version.split_once(" (") {
        Some((version, revision)) => format!("{version}+{}", revision.trim_end_matches(')')),
        None => build_version.to_string(),
    }
}

/// An install's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State<'a> {
    /// No install is running. Clears an interrupted install's progress.
    Idle,
    /// The install has written `percentage` of the image. Clears the last
    /// install's error.
    Installing { percentage: u8 },
    /// The install failed with this error.
    Failed(&'a str),
}

/// Returns the payload of the `update` entity's state topic.
#[must_use]
pub fn state(installed_version: &str, state: State) -> String {
    let mut payload = json!({ "installed_version": installed_version });
    match state {
        State::Idle => {
            payload["in_progress"] = false.into();
            payload["update_percentage"] = Value::Null;
        }
        State::Installing { percentage } => {
            payload["in_progress"] = true.into();
            payload["update_percentage"] = percentage.into();
            payload["release_summary"] = "".into();
        }
        State::Failed(error) => {
            payload["in_progress"] = false.into();
            payload["update_percentage"] = Value::Null;
            payload["release_summary"] = format!("The last install failed: {error}").into();
        }
    }
    payload.to_string()
}

/// What an install command says: the topic that holds the signed image.
#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct Command {
    pub image: String,
}

impl Command {
    /// Parses a command. An empty payload is a cleared command: `None`.
    ///
    /// # Errors
    ///
    /// Returns an error when the payload is not a command.
    pub fn parse(payload: &[u8]) -> Result<Option<Self>, String> {
        if payload.is_empty() {
            return Ok(None);
        }
        let command: Self = serde_json::from_slice(payload).map_err(|e| {
            format!("Invalid install command, expected {{\"image\": \"<topic>\"}}: {e}")
        })?;
        if command.image.is_empty() || command.image.contains(['+', '#']) {
            return Err(format!(
                "Invalid install command: image must be a topic without wildcards, not '{}'",
                command.image
            ));
        }
        Ok(Some(command))
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::json!({ "image": self.image }).to_string()
    }
}

/// The app descriptor (`esp_app_desc_t`) follows the image header (24 bytes)
/// and the first segment's header (8 bytes).
const APP_DESC_OFFSET: usize = 32;
const APP_DESC_MAGIC: u32 = 0xABCD_5432;
/// `app_elf_sha256` in `esp_app_desc_t`.
const ELF_SHA256_OFFSET: usize = APP_DESC_OFFSET + 144;

/// Returns the SHA-256 of the ELF file that an app image was made from, from
/// the image's first bytes.
#[must_use]
pub fn elf_sha256(image: &[u8]) -> Option<[u8; 32]> {
    let magic = image.get(APP_DESC_OFFSET..APP_DESC_OFFSET + 4)?;
    if u32::from_le_bytes(magic.try_into().ok()?) != APP_DESC_MAGIC {
        return None;
    }
    image
        .get(ELF_SHA256_OFFSET..ELF_SHA256_OFFSET + 32)?
        .try_into()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elf_sha256_of_image() {
        let mut image = vec![0u8; 256];
        image[APP_DESC_OFFSET..APP_DESC_OFFSET + 4].copy_from_slice(&APP_DESC_MAGIC.to_le_bytes());
        image[ELF_SHA256_OFFSET..ELF_SHA256_OFFSET + 32].fill(7);
        assert_eq!(elf_sha256(&image), Some([7; 32]));
        assert_eq!(elf_sha256(&image[..100]), None);
        image[APP_DESC_OFFSET] = 0;
        assert_eq!(elf_sha256(&image), None);
    }

    #[test]
    fn topics() {
        assert_eq!(
            install_topic("ruuvi2mqtt", "b1"),
            "ruuvi2mqtt/firmware/install/b1"
        );
        assert_eq!(
            image_topic("ruuvi2mqtt", "b1"),
            "ruuvi2mqtt/firmware/board/b1"
        );
        assert_eq!(
            release_image_topic("ruuvi2mqtt", "esp32c6"),
            "ruuvi2mqtt/firmware/esp32c6"
        );
        assert_eq!(manifest_topic("ruuvi2mqtt"), "ruuvi2mqtt/firmware/manifest");
        assert_eq!(
            state_topic("ruuvi2mqtt", "b1"),
            "ruuvi2mqtt/firmware/state/b1"
        );
    }

    #[test]
    fn installed_versions() {
        assert_eq!(installed_version("1.10.0"), "1.10.0");
        assert_eq!(
            installed_version("1.11.0-dev (83e48fb)"),
            "1.11.0-dev+83e48fb"
        );
        assert_eq!(
            installed_version("1.11.0-dev (83e48fb-dirty)"),
            "1.11.0-dev+83e48fb-dirty"
        );
    }

    #[test]
    fn states() {
        assert_eq!(
            state("1.10.0", State::Idle),
            r#"{"in_progress":false,"installed_version":"1.10.0","update_percentage":null}"#
        );
        assert_eq!(
            state("1.10.0", State::Installing { percentage: 40 }),
            r#"{"in_progress":true,"installed_version":"1.10.0","release_summary":"","update_percentage":40}"#
        );
        assert_eq!(
            state("1.10.0", State::Failed("No more of the image within 30s")),
            r#"{"in_progress":false,"installed_version":"1.10.0","release_summary":"The last install failed: No more of the image within 30s","update_percentage":null}"#
        );
    }

    #[test]
    fn parse() {
        let command = Command {
            image: image_topic("r", "b1"),
        };
        assert_eq!(
            Command::parse(command.to_json().as_bytes()),
            Ok(Some(command))
        );
        assert_eq!(Command::parse(b""), Ok(None));
        for bad in [
            &b"{}"[..],
            b"not json",
            br#"{"image":""}"#,
            br#"{"image":"r/#"}"#,
        ] {
            assert!(
                Command::parse(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
