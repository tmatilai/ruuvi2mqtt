//! The MQTT topics and the install command of an OTA update (README.md, OTA
//! updates), shared by the firmware and the host tool.

use serde::Deserialize;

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
