//! The simulated advertisements: a Ruuvi Air's data formats 6 and E1, a
//! `RuuviTag`'s data format 5, and the advertising data around them. No ESP-IDF
//! here, so the tests run on the host.
//!
//! Layouts: <https://docs.ruuvi.com/communication/bluetooth-advertisements>.
//! The encoding follows Ruuvi's encoder,
//! <https://github.com/ruuvi/ruuvi.endpoints.c>, and not the decoder that the
//! app uses: a bug copied from the decoder would go unnoticed.
//! The Air's advertising data mirrors its firmware's `src/ble_adv.c`.

pub mod cases;

use cases::{AIR_CASES, Air, CASES, RUUVITAG_CASES, RuuviTag};

const MANUFACTURER_ID: [u8; 2] = 0x0499_u16.to_le_bytes();
const SERVICE_UUID: [u8; 2] = 0xFC98_u16.to_le_bytes();

const AD_FLAGS: u8 = 0x01;
const AD_UUID16_ALL: u8 = 0x03;
const AD_MANUFACTURER_DATA: u8 = 0xFF;
/// LE General Discoverable, BR/EDR not supported.
const FLAGS_GENERAL_NO_BREDR: u8 = 0x06;

const FLAG_CALIBRATING: u8 = 0x01;
// Bit 0 of the VOC and `NOx` indexes, as `re_encode_u9` in Ruuvi's encoder
// encodes them.
const FLAG_VOC_BIT0: u8 = 0x40;
const FLAG_NOX_BIT0: u8 = 0x80;

/// The number of valid sequence numbers in E1: `0xFFFFFF` is "not available".
pub const SEQUENCES: u32 = 0x00FF_FFFF;
/// The same in data format 5.
const SEQUENCES_FORMAT_5: u32 = 0xFFFF;

/// The acceleration in mg, and the movement counter, of Ruuvi's valid test
/// vector of data format 5.
const ACCELERATION: [i16; 3] = [4, -4, 1036];
const MOVEMENTS: u8 = 66;

fn case<T: Copy>(cases: &[T; CASES], sequence: u32) -> T {
    cases[sequence as usize % CASES]
}

impl Air {
    #[must_use]
    pub fn at(sequence: u32) -> Self {
        case(&AIR_CASES, sequence)
    }

    /// Format 6, after the manufacturer ID: 20 bytes. It has only the low byte
    /// of the sequence number.
    #[must_use]
    pub fn format6(&self, sequence: u32, mac: &[u8; 6]) -> [u8; 20] {
        let mut b = [0; 20];
        b[0] = 0x06;
        self.write_climate(&mut b[1..7]);
        b[7..9].copy_from_slice(&pm(self.pm2_5));
        b[9..11].copy_from_slice(&co2(self.co2));
        b[13] = luminosity_code(self.luminosity);
        // b[14] is reserved.
        b[15] = low_byte(sequence);
        [b[11], b[12], b[16]] = self.indexes_and_flags();
        b[17..20].copy_from_slice(&mac[3..]);
        b
    }

    /// Format E1, after the manufacturer ID: 40 bytes.
    #[must_use]
    pub fn e1(&self, sequence: u32, mac: &[u8; 6]) -> [u8; 40] {
        let mut b = [0; 40];
        b[0] = 0xE1;
        self.write_climate(&mut b[1..7]);
        b[7..9].copy_from_slice(&pm(self.pm1));
        b[9..11].copy_from_slice(&pm(self.pm2_5));
        b[11..13].copy_from_slice(&pm(self.pm4));
        b[13..15].copy_from_slice(&pm(self.pm10));
        b[15..17].copy_from_slice(&co2(self.co2));
        let luminosity = code(self.luminosity, 0.0, 144_284.0, 100.0, 0x00FF_FFFF);
        b[19..22].copy_from_slice(&u24(luminosity));
        // b[22..25] is reserved.
        b[25..28].copy_from_slice(&u24(sequence));
        [b[17], b[18], b[28]] = self.indexes_and_flags();
        // b[29..34] is reserved.
        b[34..40].copy_from_slice(mac);
        b
    }

    /// Temperature, humidity and pressure, the same in both formats.
    fn write_climate(&self, b: &mut [u8]) {
        b[0..2].copy_from_slice(&temperature(self.temperature));
        b[2..4].copy_from_slice(&u16_code(self.humidity, 0.0, 100.0, 400.0));
        b[4..6].copy_from_slice(&pressure(self.pressure));
    }

    /// Returns the VOC byte, the `NOx` byte and the flags byte. The first two
    /// have bits 8–1 of the indexes, and the flags have bit 0 of each.
    fn indexes_and_flags(&self) -> [u8; 3] {
        let voc = code(self.voc, 0.0, 500.0, 1.0, 0x1FF);
        let nox = code(self.nox, 0.0, 500.0, 1.0, 0x1FF);
        let mut flags = 0;
        if self.calibrating {
            flags |= FLAG_CALIBRATING;
        }
        if voc & 1 != 0 {
            flags |= FLAG_VOC_BIT0;
        }
        if nox & 1 != 0 {
            flags |= FLAG_NOX_BIT0;
        }
        [low_byte(voc >> 1), low_byte(nox >> 1), flags]
    }
}

impl RuuviTag {
    #[must_use]
    pub fn at(sequence: u32) -> Self {
        case(&RUUVITAG_CASES, sequence)
    }

    /// Format 5, after the manufacturer ID: 24 bytes.
    #[must_use]
    pub fn format5(&self, sequence: u32, mac: &[u8; 6]) -> [u8; 24] {
        let mut b = [0; 24];
        b[0] = 0x05;
        b[1..3].copy_from_slice(&temperature(self.temperature));
        b[3..5].copy_from_slice(&u16_code(self.humidity, 0.0, 163.835, 400.0));
        b[5..7].copy_from_slice(&pressure(self.pressure));
        b[7..13].copy_from_slice(ACCELERATION.map(i16::to_be_bytes).as_flattened());
        let battery = code(self.battery, 1.6, 3.646, 1000.0, 0x7FF);
        let tx_power = code(self.tx_power, -40.0, 20.0, 0.5, 0x1F);
        b[13..15].copy_from_slice(&low_u16(battery << 5 | tx_power));
        b[15] = MOVEMENTS;
        b[16..18].copy_from_slice(&low_u16(sequence % SEQUENCES_FORMAT_5));
        b[18..24].copy_from_slice(mac);
        b
    }
}

/// The Air's legacy advertising data: flags, the Ruuvi service UUID, and
/// format 6. 31 bytes, the legacy maximum.
#[must_use]
pub fn legacy_adv_data(sequence: u32, mac: &[u8; 6]) -> Vec<u8> {
    let mut data = vec![2, AD_FLAGS, FLAGS_GENERAL_NO_BREDR];
    push_uuid(&mut data);
    push_manufacturer_data(&mut data, &Air::at(sequence).format6(sequence, mac));
    data
}

/// The Air's extended advertising data: E1, then the Ruuvi service UUID.
#[must_use]
pub fn extended_adv_data(sequence: u32, mac: &[u8; 6]) -> Vec<u8> {
    let mut data = Vec::with_capacity(48);
    push_manufacturer_data(&mut data, &Air::at(sequence).e1(sequence, mac));
    push_uuid(&mut data);
    data
}

/// The `RuuviTag`'s advertising data: flags and format 5. 31 bytes.
#[must_use]
pub fn ruuvitag_adv_data(sequence: u32, mac: &[u8; 6]) -> Vec<u8> {
    let mut data = vec![2, AD_FLAGS, FLAGS_GENERAL_NO_BREDR];
    push_manufacturer_data(&mut data, &RuuviTag::at(sequence).format5(sequence, mac));
    data
}

/// The name in a legacy scan response, from the last two MAC bytes.
#[must_use]
pub fn name(mac: &[u8; 6]) -> String {
    format!("Ruuvi {:02X}{:02X}", mac[4], mac[5])
}

fn push_uuid(data: &mut Vec<u8>) {
    data.extend([3, AD_UUID16_ALL]);
    data.extend(SERVICE_UUID);
}

fn push_manufacturer_data(data: &mut Vec<u8>, payload: &[u8]) {
    let len = u8::try_from(1 + MANUFACTURER_ID.len() + payload.len()).expect("fits in an AD");
    data.extend([len, AD_MANUFACTURER_DATA]);
    data.extend(MANUFACTURER_ID);
    data.extend(payload);
}

/// Encodes a value as the number of `1 / ratio` steps from `min`, after
/// clipping it to `min`–`max`.
fn code(value: Option<f64>, min: f64, max: f64, ratio: f64, not_available: u32) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clipped to at least min"
    )]
    value.map_or(not_available, |v| {
        ((v.clamp(min, max) - min) * ratio).round() as u32
    })
}

fn u16_code(value: Option<f64>, min: f64, max: f64, ratio: f64) -> [u8; 2] {
    low_u16(code(value, min, max, ratio, 0xFFFF))
}

fn temperature(value: Option<f64>) -> [u8; 2] {
    #[expect(clippy::cast_possible_truncation, reason = "clipped")]
    let code = value.map_or(i16::MIN, |v| {
        (v.clamp(-163.835, 163.835) * 200.0).round() as i16
    });
    code.to_be_bytes()
}

fn pressure(value: Option<f64>) -> [u8; 2] {
    u16_code(value, 50_000.0, 115_534.0, 1.0)
}

fn pm(value: Option<f64>) -> [u8; 2] {
    u16_code(value, 0.0, 6553.4, 10.0)
}

fn co2(value: Option<f64>) -> [u8; 2] {
    u16_code(value, 0.0, 65_534.0, 1.0)
}

/// Format 6's luminosity: a log scale from 0 to 65535 lx in 254 steps.
fn luminosity_code(lux: Option<f64>) -> u8 {
    let log = lux.map(|lux| lux.clamp(0.0, 65_535.0).ln_1p());
    let max = 65_536_f64.ln();
    low_byte(code(log, 0.0, max, 254.0 / max, 0xFF))
}

fn low_byte(value: u32) -> u8 {
    value.to_le_bytes()[0]
}

fn low_u16(value: u32) -> [u8; 2] {
    let [_, _, b @ ..] = value.to_be_bytes();
    b
}

fn u24(value: u32) -> [u8; 3] {
    let [_, b @ ..] = value.to_be_bytes();
    b
}

/// Which advertising sets to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "one per set")]
pub struct Sets {
    /// Format 6, legacy, on the 1M PHY.
    pub legacy: bool,
    /// E1, extended, 1M primary and 2M secondary PHY.
    pub extended: bool,
    /// E1, extended, on the Coded PHY.
    pub coded: bool,
    /// Format 5, legacy, on the 1M PHY, from an address of its own.
    pub ruuvitag: bool,
}

impl Sets {
    pub const ALL: Self = Self {
        legacy: true,
        extended: true,
        coded: true,
        ruuvitag: true,
    };
    pub const NONE: Self = Self {
        legacy: false,
        extended: false,
        coded: false,
        ruuvitag: false,
    };

    /// Parses a comma-separated list of `legacy`, `extended`, `coded` and
    /// `ruuvitag`.
    ///
    /// # Errors
    ///
    /// On an unknown name or an empty list.
    pub fn parse(list: &str) -> Result<Self, String> {
        let mut sets = Self::NONE;
        for name in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match name {
                "legacy" => sets.legacy = true,
                "extended" => sets.extended = true,
                "coded" => sets.coded = true,
                "ruuvitag" => sets.ruuvitag = true,
                _ => return Err(format!("unknown advertising set {name:?}")),
            }
        }
        if sets == Self::NONE {
            return Err("no advertising sets".to_string());
        }
        Ok(sets)
    }
}

/// Parses a MAC like `C0:FF:EE:00:A1:12`. An Air's address is static
/// random, so the two top bits must be set.
///
/// # Errors
///
/// When the MAC is malformed or not a static random address.
pub fn parse_mac(text: &str) -> Result<[u8; 6], String> {
    let mut mac = [0; 6];
    let mut parts = text.split(':');
    for byte in &mut mac {
        let part = parts
            .next()
            .ok_or_else(|| format!("too short MAC {text:?}"))?;
        *byte = u8::from_str_radix(part, 16).map_err(|_| format!("bad MAC {text:?}"))?;
    }
    if parts.next().is_some() {
        return Err(format!("too long MAC {text:?}"));
    }
    if mac[0] & 0xC0 != 0xC0 {
        return Err(format!("{text} is not a static random address"));
    }
    Ok(mac)
}

/// A static random address from a chip's MAC, so each board gets its own.
#[must_use]
pub fn static_random(mut mac: [u8; 6]) -> [u8; 6] {
    mac[0] |= 0xC0;
    mac
}

/// Returns the `RuuviTag`'s address: the Air's, with the last byte one higher.
/// The app's configuration has one `model` per address, so the Air and the
/// `RuuviTag` need different addresses.
#[must_use]
pub fn ruuvitag_mac(mut air: [u8; 6]) -> [u8; 6] {
    air[5] = air[5].wrapping_add(1);
    air
}

#[must_use]
pub fn format_mac(mac: &[u8; 6]) -> String {
    mac.map(|b| format!("{b:02X}")).join(":")
}

/// How often the LED breathes, in ms.
pub const PULSE_PERIOD_MS: u32 = 6000;
/// How long one breath lasts, in ms. The LED is dark for the rest.
pub const PULSE_MS: u32 = 2000;

/// The LED's brightness, 0–255, `ms` into its cycle: a slow breath that
/// rises and falls, then a dark pause.
#[must_use]
pub fn pulse_level(ms: u32) -> u8 {
    let t = ms % PULSE_PERIOD_MS;
    if t >= PULSE_MS {
        return 0;
    }
    let x = f64::from(t) / f64::from(PULSE_MS);
    // A raised cosine, squared, as the eye sees dim light as brighter.
    let s = (1.0 - (std::f64::consts::TAU * x).cos()) / 2.0;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0–255
    let level = (s * s * 255.0).round() as u8;
    level
}

/// An `RRGGBB` color scaled to a brightness level, as WS2812 GRB bytes.
#[must_use]
pub fn ws2812_grb(color: u32, level: u8) -> [u8; 3] {
    let [_, r, g, b] = color.to_be_bytes();
    let scale = |c: u8| {
        #[allow(clippy::cast_possible_truncation)] // at most 255
        let v = (u16::from(c) * u16::from(level) / 255) as u8;
        v
    };
    [scale(g), scale(r), scale(b)]
}

/// Parses an `RRGGBB` color.
///
/// # Errors
///
/// When it isn't six hex digits.
pub fn parse_color(text: &str) -> Result<u32, String> {
    if text.len() != 6 {
        return Err(format!("color '{text}' isn't six hex digits, RRGGBB"));
    }
    u32::from_str_radix(text, 16)
        .map_err(|_| format!("color '{text}' isn't six hex digits, RRGGBB"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruuvi_sensor_protocol::{
        BatteryPotential, Calibration, CarbonDioxide, Humidity, Luminosity, MacAddress,
        MeasurementSequenceNumber, NitrogenOxides, ParticulateMatter, Pressure, SensorValues,
        Temperature, TransmitterPower, VolatileOrganicCompounds,
    };

    const MAC: [u8; 6] = [0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F];

    /// The values of the specs' valid test vectors.
    const SPEC: Air = Air {
        temperature: Some(29.5),
        humidity: Some(55.3),
        pressure: Some(101_102.0),
        pm1: Some(10.1),
        pm2_5: Some(11.2),
        pm4: Some(121.3),
        pm10: Some(455.4),
        co2: Some(201.0),
        voc: Some(20.0),
        nox: Some(4.0),
        luminosity: Some(13_027.0),
        calibrating: true,
    };

    const AIR_NOT_AVAILABLE: Air = Air {
        pm1: None,
        calibrating: false,
        ..AIR_CASES[12]
    };

    fn decode(adv_data: &[u8]) -> SensorValues {
        // Find the manufacturer data AD structure.
        let mut rest = adv_data;
        while let [len, ad_type, ..] = *rest {
            let (ad, tail) = rest.split_at(usize::from(len) + 1);
            if ad_type == AD_MANUFACTURER_DATA {
                let id = u16::from_le_bytes([ad[2], ad[3]]);
                return SensorValues::from_manufacturer_specific_data(id, &ad[4..]).unwrap();
            }
            rest = tail;
        }
        panic!("no manufacturer data in {adv_data:02X?}");
    }

    #[test]
    fn e1_matches_the_spec_vector() {
        let expected = [
            0xE1, 0x17, 0x0C, 0x56, 0x68, 0xC7, 0x9E, 0x00, 0x65, 0x00, 0x70, 0x04, 0xBD, 0x11,
            0xCA, 0x00, 0xC9, 0x0A, 0x02, 0x13, 0xE0, 0xAC, 0x00, 0x00, 0x00, 0xDE, 0xCD, 0xEE,
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        assert_eq!(SPEC.e1(0x00DE_CDEE, &MAC), expected);
    }

    #[test]
    fn format6_matches_the_spec_vector() {
        let air = Air {
            voc: Some(10.0),
            nox: Some(2.0),
            luminosity: Some(13_026.67),
            calibrating: false,
            ..SPEC
        };
        let expected = [
            0x06, 0x17, 0x0C, 0x56, 0x68, 0xC7, 0x9E, 0x00, 0x70, 0x00, 0xC9, 0x05, 0x01, 0xD9,
            0x00, 0xCD, 0x00, 0x4C, 0x88, 0x4F,
        ];
        assert_eq!(air.format6(0xCD, &MAC), expected);
    }

    // The minimum, maximum and "not available" vectors are from the tests of
    // Ruuvi's encoder. Their address is replaced with `MAC`, and format 5's
    // acceleration and movement counter with `ACCELERATION` and `MOVEMENTS`.
    // The sound levels and the button and clock flags are 0, as the simulator
    // doesn't send them.

    #[test]
    fn e1_matches_ruuvis_encoder() {
        #[rustfmt::skip]
        let min = [
            0xE1, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        #[rustfmt::skip]
        let max = [
            0xE1, 0x7F, 0xFF, 0x9C, 0x40, 0xFF, 0xFE, 0xFF, 0xFE, 0xFF, 0xFE, 0xFF, 0xFE, 0xFF,
            0xFE, 0xFF, 0xFE, 0xFA, 0xFA, 0xDC, 0x28, 0xF0, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFE,
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        #[rustfmt::skip]
        let not_available = [
            0xE1, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF,
            0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        assert_eq!(AIR_CASES[1].e1(0, &MAC), min);
        assert_eq!(AIR_CASES[2].e1(SEQUENCES - 1, &MAC), max);
        assert_eq!(AIR_NOT_AVAILABLE.e1(SEQUENCES, &MAC), not_available);
    }

    #[test]
    fn format6_matches_ruuvis_encoder() {
        #[rustfmt::skip]
        let min = [
            0x06, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x4C, 0x88, 0x4F,
        ];
        #[rustfmt::skip]
        let max = [
            0x06, 0x7F, 0xFF, 0x9C, 0x40, 0xFF, 0xFE, 0xFF, 0xFE, 0xFF, 0xFE, 0xFA, 0xFA, 0xFE,
            0x00, 0xFF, 0x01, 0x4C, 0x88, 0x4F,
        ];
        #[rustfmt::skip]
        let not_available = [
            0x06, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0x00, 0xFF, 0xC0, 0x4C, 0x88, 0x4F,
        ];
        assert_eq!(AIR_CASES[1].format6(0, &MAC), min);
        assert_eq!(AIR_CASES[2].format6(0xFF, &MAC), max);
        assert_eq!(AIR_NOT_AVAILABLE.format6(0xFF, &MAC), not_available);
    }

    #[test]
    fn format5_matches_ruuvis_encoder() {
        #[rustfmt::skip]
        let valid = [
            0x05, 0x12, 0xFC, 0x53, 0x94, 0xC3, 0x7C, 0x00, 0x04, 0xFF, 0xFC, 0x04, 0x0C, 0xAC,
            0x36, 0x42, 0x00, 0xCD, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        #[rustfmt::skip]
        let min = [
            0x05, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0xFF, 0xFC, 0x04, 0x0C, 0x00,
            0x00, 0x42, 0x00, 0x00, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        #[rustfmt::skip]
        let max = [
            0x05, 0x7F, 0xFF, 0xFF, 0xFE, 0xFF, 0xFE, 0x00, 0x04, 0xFF, 0xFC, 0x04, 0x0C, 0xFF,
            0xDE, 0x42, 0xFF, 0xFE, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        #[rustfmt::skip]
        let not_available = [
            0x05, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x04, 0xFF, 0xFC, 0x04, 0x0C, 0xFF,
            0xFF, 0x42, 0x00, 0x00, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ];
        assert_eq!(RUUVITAG_CASES[0].format5(205, &MAC), valid);
        assert_eq!(RUUVITAG_CASES[1].format5(0, &MAC), min);
        assert_eq!(RUUVITAG_CASES[2].format5(0xFFFE, &MAC), max);
        // The sequence number skips its own "not available", 0xFFFF.
        assert_eq!(RUUVITAG_CASES[12].format5(0xFFFF, &MAC), not_available);
    }

    #[test]
    fn index_bit_0_goes_to_the_flags() {
        for (voc, nox, calibrating, bytes) in [
            (101.0, 1.0, true, [0x32, 0x00, 0xC1]),
            (70.0, 1.0, false, [0x23, 0x00, 0x80]),
            (500.0, 300.0, false, [0xFA, 0x96, 0x00]),
        ] {
            let air = Air {
                voc: Some(voc),
                nox: Some(nox),
                calibrating,
                ..SPEC
            };
            let e1 = air.e1(0, &MAC);
            assert_eq!([e1[17], e1[18], e1[28]], bytes, "{voc} {nox}");
            let format6 = air.format6(0, &MAC);
            assert_eq!([format6[11], format6[12], format6[16]], bytes);
        }
    }

    /// Converts a value to the decoder's integer unit.
    fn units(value: Option<f64>, per_unit: f64) -> Option<i64> {
        #[expect(clippy::cast_possible_truncation, reason = "small")]
        value.map(|v| (v * per_unit).round() as i64)
    }

    /// Asserts the decoded temperature, humidity and pressure, which every
    /// format has.
    fn assert_climate(
        values: &SensorValues,
        [temperature, humidity, pressure]: [Option<f64>; 3],
        context: &str,
    ) {
        assert_eq!(
            [
                values.temperature_as_millicelsius().map(i64::from),
                values.humidity_as_ppm().map(i64::from),
                values.pressure_as_pascals().map(i64::from),
            ],
            [
                units(temperature, 1000.0),
                units(humidity, 10_000.0),
                units(pressure, 1.0),
            ],
            "{context}"
        );
    }

    #[test]
    fn air_cases_decode() {
        for sequence in (0..).take(CASES) {
            let air = Air::at(sequence);
            let legacy = legacy_adv_data(sequence, &MAC);
            let extended = extended_adv_data(sequence, &MAC);
            assert_eq!(legacy.len(), 31);
            assert_eq!(extended.len(), 48);
            let e1 = decode(&extended);
            let f6 = decode(&legacy);

            for (format, values) in [("E1", &e1), ("6", &f6)] {
                let context = format!("case {sequence}, format {format}");
                let climate = [air.temperature, air.humidity, air.pressure];
                assert_climate(values, climate, &context);
                assert_eq!(
                    [
                        values.pm2_5_as_nanograms_per_cubic_meter().map(i64::from),
                        values.carbon_dioxide_as_ppm().map(i64::from),
                        values.voc_index().map(i64::from),
                        values.nox_index().map(i64::from),
                    ],
                    [
                        units(air.pm2_5, 1000.0),
                        units(air.co2, 1.0),
                        units(air.voc, 1.0),
                        units(air.nox, 1.0),
                    ],
                    "{context}"
                );
                assert_eq!(values.calibration_in_progress(), Some(air.calibrating));
                assert_eq!(values.measurement_sequence_number(), Some(sequence));
            }
            assert_eq!(
                [
                    e1.pm1_0_as_nanograms_per_cubic_meter().map(i64::from),
                    e1.pm4_0_as_nanograms_per_cubic_meter().map(i64::from),
                    e1.pm10_0_as_nanograms_per_cubic_meter().map(i64::from),
                    e1.luminosity_as_millilux().map(i64::from),
                ],
                [
                    units(air.pm1, 1000.0),
                    units(air.pm4, 1000.0),
                    units(air.pm10, 1000.0),
                    units(air.luminosity, 1000.0),
                ],
                "case {sequence}"
            );
            assert_eq!(e1.mac_address(), Some(MAC));
            assert_eq!(f6.mac_address(), Some([0, 0, 0, 0x4C, 0x88, 0x4F]));
            // Format 6's steps are 4.5 % apart, and end at 65535 lx.
            match (f6.luminosity_as_millilux(), air.luminosity) {
                (Some(decoded), Some(lux)) => {
                    let ratio = (f64::from(decoded) / 1000.0 + 1.0) / (lux.min(65_535.0) + 1.0);
                    assert!((0.977..1.023).contains(&ratio), "case {sequence}: {ratio}");
                }
                (decoded, lux) => assert_eq!((decoded, lux), (None, None), "case {sequence}"),
            }
        }
    }

    #[test]
    fn ruuvitag_cases_decode() {
        for sequence in (0..).take(CASES) {
            let tag = RuuviTag::at(sequence);
            let data = ruuvitag_adv_data(sequence, &MAC);
            assert_eq!(data.len(), 31);
            let values = decode(&data);
            let context = format!("case {sequence}");
            let climate = [tag.temperature, tag.humidity, tag.pressure];
            assert_climate(&values, climate, &context);
            assert_eq!(
                [
                    values.battery_potential_as_millivolts().map(i64::from),
                    values.tx_power_as_dbm().map(i64::from),
                ],
                [units(tag.battery, 1000.0), units(tag.tx_power, 1.0)],
                "{context}"
            );
            assert_eq!(values.measurement_sequence_number(), Some(sequence));
            assert_eq!(values.mac_address(), Some(MAC));
        }
    }

    #[test]
    fn name_uses_the_last_mac_bytes() {
        assert_eq!(name(&MAC), "Ruuvi 884F");
    }

    #[test]
    fn parses_sets() {
        assert_eq!(Sets::parse("legacy,extended,coded,ruuvitag"), Ok(Sets::ALL));
        assert_eq!(
            Sets::parse(" extended "),
            Ok(Sets {
                legacy: false,
                extended: true,
                coded: false,
                ruuvitag: false,
            })
        );
        assert!(Sets::parse("").is_err());
        assert!(Sets::parse("legacy,2m").is_err());
    }

    #[test]
    fn parses_macs() {
        assert_eq!(parse_mac("CB:B8:33:4C:88:4F"), Ok(MAC));
        assert_eq!(format_mac(&MAC), "CB:B8:33:4C:88:4F");
        assert!(parse_mac("CB:B8:33:4C:88").is_err());
        assert!(parse_mac("CB:B8:33:4C:88:4F:00").is_err());
        assert!(parse_mac("CB:B8:33:4C:88:XX").is_err());
        assert!(parse_mac("0B:B8:33:4C:88:4F").is_err());
    }

    #[test]
    fn static_random_sets_the_top_bits() {
        assert_eq!(static_random([0x0B, 1, 2, 3, 4, 5]), [0xCB, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn pulse_breathes_then_pauses() {
        assert_eq!(pulse_level(0), 0);
        assert_eq!(pulse_level(PULSE_MS / 2), 255);
        assert_eq!(pulse_level(PULSE_MS), 0);
        assert_eq!(pulse_level(PULSE_PERIOD_MS - 1), 0);
        assert_eq!(pulse_level(PULSE_PERIOD_MS + PULSE_MS / 2), 255);
        // Rises steadily to the peak.
        let rise: Vec<u8> = (0..=PULSE_MS / 2).step_by(100).map(pulse_level).collect();
        assert!(rise.windows(2).all(|w| w[0] <= w[1]), "{rise:?}");
    }

    #[test]
    fn scales_the_color() {
        assert_eq!(ws2812_grb(0x10_20_30, 255), [0x20, 0x10, 0x30]);
        assert_eq!(ws2812_grb(0x10_20_30, 0), [0, 0, 0]);
        assert_eq!(ws2812_grb(0xFF_00_80, 128), [0, 128, 64]);
    }

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("000020"), Ok(0x20));
        assert_eq!(parse_color("FF8000"), Ok(0xFF_80_00));
        assert!(parse_color("00002").is_err());
        assert!(parse_color("00002G").is_err());
    }
}
