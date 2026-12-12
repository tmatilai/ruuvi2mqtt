//! An Air's VOC and `NOx` indexes: a copy of `air_indexes` in the app's
//! `src/ruuvi/sensor_data.rs`, which says why the crate's decoder isn't used.

// TODO(lautat/ruuvi-sensor-protocol-rs#3): Remove this module and use the
// crate's `voc_index()` and `nox_index()` once a release has the fix.

use crate::payload::{FORMAT_6, FORMAT_E1};

const NOT_AVAILABLE: u16 = 0x1FF;
const VOC_FLAG_BIT: u8 = 6;
const NOX_FLAG_BIT: u8 = 7;

/// Returns the VOC and `NOx` indexes of a data format E1 or 6 payload, which
/// starts with the format byte. Other formats have none.
#[must_use]
pub fn decode(payload: &[u8]) -> (Option<u16>, Option<u16>) {
    let (voc, nox, flags) = match payload.first() {
        Some(&FORMAT_E1) => (17, 18, 28),
        Some(&FORMAT_6) => (11, 12, 16),
        _ => return (None, None),
    };
    let Some(&flags) = payload.get(flags) else {
        return (None, None);
    };
    let index = |offset: usize, flag_bit: u8| {
        let value = (u16::from(payload[offset]) << 1) | u16::from((flags >> flag_bit) & 1);
        (value != NOT_AVAILABLE).then_some(value)
    };
    (index(voc, VOC_FLAG_BIT), index(nox, NOX_FLAG_BIT))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns a zeroed payload in data format `format`, with the given VOC
    /// byte, `NOx` byte and flags.
    fn payload(format: u8, voc: u8, nox: u8, flags: u8) -> Vec<u8> {
        let (len, offsets) = match format {
            FORMAT_E1 => (40, [17, 18, 28]),
            _ => (20, [11, 12, 16]),
        };
        let mut payload = vec![0; len];
        payload[0] = format;
        for (offset, byte) in offsets.into_iter().zip([voc, nox, flags]) {
            payload[offset] = byte;
        }
        payload
    }

    #[test]
    fn takes_bit_0_from_the_flags() {
        for (format, voc, nox, flags, expected) in [
            (FORMAT_E1, 0x32, 0x00, 0xFD, (Some(101), Some(1))),
            (FORMAT_6, 0x32, 0x00, 0xD5, (Some(101), Some(1))),
            (FORMAT_E1, 0x23, 0x00, 0xB8, (Some(70), Some(1))),
            (FORMAT_E1, 0xFA, 0xFA, 0x00, (Some(500), Some(500))),
            (FORMAT_E1, 0xFF, 0xFF, 0xC0, (None, None)),
            (FORMAT_6, 0xFF, 0x00, 0x40, (None, Some(0))),
        ] {
            assert_eq!(decode(&payload(format, voc, nox, flags)), expected);
        }
    }

    #[test]
    fn needs_the_flags_byte() {
        assert_eq!(decode(&payload(FORMAT_E1, 1, 1, 0)[..28]), (None, None));
        assert_eq!(decode(&[]), (None, None));
    }

    #[test]
    fn other_formats_have_none() {
        assert_eq!(decode(&payload(5, 0x32, 0x00, 0xFD)), (None, None));
    }

    #[test]
    fn crate_decodes_air_indexes_wrong() {
        use ruuvi_sensor_protocol::{NitrogenOxides, SensorValues, VolatileOrganicCompounds};

        let data = payload(FORMAT_E1, 0x32, 0x00, 0xFD);
        let values = SensorValues::from_manufacturer_specific_data(0x0499, data).unwrap();
        assert_eq!(
            (values.voc_index(), values.nox_index()),
            (Some(306), Some(256)),
            "ruuvi-sensor-protocol decodes VOC and NOx correctly now: see the TODO in air_index.rs",
        );
    }
}
