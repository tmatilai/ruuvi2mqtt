//! A reading's decoded values, with the unit conversions and the low battery
//! check.

use ruuvi_sensor_protocol::{
    BatteryPotential, Calibration, CarbonDioxide, Humidity, Luminosity, ParticulateMatter,
    Pressure, SensorValues, Temperature, TransmitterPower,
};

use crate::ruuvi::BDAddr;
use crate::ruuvi::formats::{FORMAT_6, FORMAT_E1};

const NOT_AVAILABLE: u16 = 0x1FF;
const VOC_FLAG_BIT: u8 = 6;
const NOX_FLAG_BIT: u8 = 7;

#[derive(Debug)]
pub struct SensorData {
    pub bdaddr: BDAddr,
    /// The data format, the payload's first byte.
    pub format: u8,
    /// The last RSSI `BlueZ` reported, in dBm.
    pub rssi: Option<i16>,
    values: SensorValues,
    voc: Option<u16>,
    nox: Option<u16>,
}

impl SensorData {
    /// Builds a reading from `payload`, the manufacturer data that starts
    /// with the format byte, and the `values` decoded from it.
    pub fn new(bdaddr: BDAddr, payload: &[u8], rssi: Option<i16>, values: SensorValues) -> Self {
        let (voc, nox) = air_indexes(payload);
        Self {
            bdaddr,
            format: payload[0],
            rssi,
            values,
            voc,
            nox,
        }
    }

    #[allow(clippy::cast_precision_loss)] // sensor value ranges are well within f32 precision
    pub fn temperature(&self) -> Option<f32> {
        self.values
            .temperature_as_millicelsius()
            .map(|v| v as f32 / 1000.0)
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn humidity(&self) -> Option<f32> {
        self.values.humidity_as_ppm().map(|v| v as f32 / 10000.0)
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn pressure(&self) -> Option<f32> {
        self.values.pressure_as_pascals().map(|v| v as f32 / 100.0)
    }

    pub fn battery(&self) -> Option<f32> {
        self.values
            .battery_potential_as_millivolts()
            .map(|v| f32::from(v) / 1000.0)
    }

    pub fn battery_low(&self) -> Option<bool> {
        let battery = self.battery()?;
        let temperature = self.temperature()?;

        // Logic copied from https://github.com/ruuvi/com.ruuvi.station/
        Some(
            (temperature <= -20.0 && battery < 2.0)
                || (temperature > -20.0 && temperature < 0.0 && battery < 2.3)
                || (temperature >= 0.0 && battery < 2.5),
        )
    }

    pub fn tx_power(&self) -> Option<i8> {
        self.values.tx_power_as_dbm()
    }

    pub fn co2(&self) -> Option<u16> {
        self.values.carbon_dioxide_as_ppm()
    }

    pub fn pm1(&self) -> Option<f32> {
        self.values
            .pm1_0_as_nanograms_per_cubic_meter()
            .map(micrograms)
    }

    pub fn pm2_5(&self) -> Option<f32> {
        self.values
            .pm2_5_as_nanograms_per_cubic_meter()
            .map(micrograms)
    }

    pub fn pm4(&self) -> Option<f32> {
        self.values
            .pm4_0_as_nanograms_per_cubic_meter()
            .map(micrograms)
    }

    pub fn pm10(&self) -> Option<f32> {
        self.values
            .pm10_0_as_nanograms_per_cubic_meter()
            .map(micrograms)
    }

    pub const fn voc(&self) -> Option<u16> {
        self.voc
    }

    pub const fn nox(&self) -> Option<u16> {
        self.nox
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn luminosity(&self) -> Option<f32> {
        self.values
            .luminosity_as_millilux()
            .map(|v| v as f32 / 1000.0)
    }

    pub fn iaqs(&self) -> Option<u8> {
        Some(iaqs(self.pm2_5()?, self.co2()?))
    }

    pub fn calibrating(&self) -> Option<bool> {
        self.values.calibration_in_progress()
    }
}

// TODO(lautat/ruuvi-sensor-protocol-rs#3): Remove `air_indexes` and use the
// crate's `voc_index()` and `nox_index()` once a release has the fix.

/// Returns the VOC and `NOx` indexes of a data format E1 or 6 payload, which
/// starts with the format byte. Other formats have none.
///
/// A payload byte holds bits 8–1 of an index and a flag bit holds bit 0, as in
/// the format specs and in Ruuvi's encoder (`re_encode_u9` in
/// <https://github.com/ruuvi/ruuvi.endpoints.c>). ruuvi-sensor-protocol 0.7.0
/// reads the flag bit as bit 8, as Ruuvi's encoder did before July 2025.
fn air_indexes(payload: &[u8]) -> (Option<u16>, Option<u16>) {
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

/// Ruuvi's indoor air quality score, 0–100, rounded like Ruuvi's apps.
/// Formula from
/// <https://docs.ruuvi.com/ruuvi-air-firmware/ruuvi-indoor-air-quality-score-iaqs>
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0–100
fn iaqs(pm2_5: f32, co2: u16) -> u8 {
    let pm2_5 = pm2_5.clamp(0.0, 60.0);
    let co2 = f32::from(co2).clamp(420.0, 2300.0);
    let distance = (pm2_5 * 100.0 / 60.0).hypot((co2 - 420.0) * 100.0 / 1880.0);
    (100.0 - distance).clamp(0.0, 100.0).round() as u8
}

#[allow(clippy::cast_precision_loss)]
fn micrograms(nanograms: u32) -> f32 {
    nanograms as f32 / 1000.0
}

#[cfg(test)]
mod tests {
    use ruuvi_sensor_protocol::SensorValues;

    use super::{SensorData, air_indexes, iaqs};
    use crate::ruuvi::BDAddr;

    /// Builds a `SensorData` from optional temperature (millicelsius) and battery (millivolts)
    /// using the `RuuviTag` data format v5 encoding.
    fn make_sensor(temp_mc: Option<i32>, battery_mv: Option<u16>) -> SensorData {
        // Temperature: raw_i16 = mc / 5; i16::MIN signals "invalid" in the v5 spec.
        #[allow(clippy::cast_possible_truncation)] // test values are always within i16 range
        let [t1, t2] = match temp_mc {
            Some(mc) => ((mc / 5) as i16).to_be_bytes(),
            None => i16::MIN.to_be_bytes(),
        };
        // Power info: top 11 bits = battery raw (mv - 1600); 0x7FF signals invalid.
        // Bottom 5 bits = tx_power raw; set to 0 (-40 dBm) for simplicity.
        let [pow1, pow2] = match battery_mv {
            Some(mv) => ((mv - 1600) << 5).to_be_bytes(),
            None => (0x7FF_u16 << 5).to_be_bytes(),
        };
        // 24-byte v5 packet: version byte + 23 data bytes.
        // Layout: temp(2), humidity(2), pressure(2), accel xyz(6), power(2), mov(1), seq(2), mac(6).
        #[rustfmt::skip]
        let payload = [
            5, t1, t2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, pow1, pow2, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let values = SensorValues::from_manufacturer_specific_data(0x0499, payload).unwrap();
        SensorData::new(BDAddr::from([0u8; 6]), &payload, None, values)
    }

    fn decode(payload: &[u8]) -> SensorData {
        let values = SensorValues::from_manufacturer_specific_data(0x0499, payload).unwrap();
        SensorData::new(BDAddr::from([0u8; 6]), payload, None, values)
    }

    /// Returns an E1 payload with the given VOC byte, `NOx` byte and flags.
    fn e1(voc: u8, nox: u8, flags: u8) -> [u8; 40] {
        #[rustfmt::skip]
        let payload = [
            0xE1, 0x10, 0xCC, 0x36, 0xB0, 0xC8, 0x7D, 0x00, 0x0C, 0x00, 0x0F, 0x00, 0x10, 0x00,
            0x11, 0x02, 0x64, voc, nox, 0x00, 0x21, 0x40, 0xFF, 0xFF, 0xFF, 0x00, 0x12, 0x34,
            flags, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01,
        ];
        payload
    }

    /// Returns a format 6 payload with the given VOC byte, `NOx` byte and flags.
    fn format_6(voc: u8, nox: u8, flags: u8) -> [u8; 20] {
        #[rustfmt::skip]
        let payload = [
            0x06, 0x10, 0xCC, 0x36, 0xB0, 0xC8, 0x7D, 0x00, 0x0F, 0x02, 0x64, voc, nox, 0x9A,
            0xFF, 0x34, flags, 0xDD, 0xEE, 0x01,
        ];
        payload
    }

    // Test vectors from the Ruuvi data format E1 and 6 specifications.
    #[test]
    fn format_e1_air_quality() {
        #[rustfmt::skip]
        let s = decode(&[
            0xE1, 0x17, 0x0C, 0x56, 0x68, 0xC7, 0x9E, 0x00, 0x65, 0x00, 0x70, 0x04, 0xBD, 0x11,
            0xCA, 0x00, 0xC9, 0x0A, 0x02, 0x13, 0xE0, 0xAC, 0x00, 0x00, 0x00, 0xDE, 0xCD, 0xEE,
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0xCB, 0xB8, 0x33, 0x4C, 0x88, 0x4F,
        ]);
        assert_eq!(s.co2(), Some(201));
        assert_eq!(s.pm1(), Some(10.1));
        assert_eq!(s.pm2_5(), Some(11.2));
        assert_eq!(s.pm4(), Some(121.3));
        assert_eq!(s.pm10(), Some(455.4));
        assert_eq!(s.voc(), Some(20));
        assert_eq!(s.nox(), Some(4));
        assert_eq!(s.luminosity(), Some(13027.0));
        assert_eq!(s.iaqs(), Some(81));
        assert_eq!(s.calibrating(), Some(true));
    }

    #[test]
    fn format_6_has_only_pm2_5() {
        #[rustfmt::skip]
        let s = decode(&[
            0x06, 0x17, 0x0C, 0x56, 0x68, 0xC7, 0x9E, 0x00, 0x70, 0x00, 0xC9, 0x05, 0x01, 0xD9,
            0x00, 0xCD, 0x00, 0x4C, 0x88, 0x4F,
        ]);
        assert_eq!(s.pm1(), None);
        assert_eq!(s.pm2_5(), Some(11.2));
        assert_eq!(s.pm4(), None);
        assert_eq!(s.pm10(), None);
        assert_eq!(s.voc(), Some(10));
        assert_eq!(s.nox(), Some(2));
        assert_eq!(s.luminosity(), Some(13026.67));
        assert_eq!(s.iaqs(), Some(81));
        assert_eq!(s.calibrating(), Some(false));
    }

    #[test]
    fn air_indexes_take_bit_0_from_the_flags() {
        for (payload, voc, nox, calibrating) in [
            (&e1(0x32, 0x00, 0xFD)[..], 101, 1, true),
            (&format_6(0x32, 0x00, 0xD5)[..], 101, 1, true),
            (&e1(0x23, 0x00, 0xB8)[..], 70, 1, false),
            (&e1(0xFA, 0xFA, 0x00)[..], 500, 500, false),
        ] {
            let s = decode(payload);
            assert_eq!(s.voc(), Some(voc));
            assert_eq!(s.nox(), Some(nox));
            assert_eq!(s.calibrating(), Some(calibrating));
        }
    }

    #[test]
    fn air_indexes_not_available() {
        assert_eq!(air_indexes(&e1(0xFF, 0xFF, 0xC0)), (None, None));
        assert_eq!(air_indexes(&format_6(0xFF, 0x00, 0x40)), (None, Some(0)));
        assert_eq!(air_indexes(&e1(0, 0, 0)[..28]), (None, None));
    }

    #[test]
    fn crate_decodes_air_indexes_wrong() {
        use ruuvi_sensor_protocol::{NitrogenOxides, VolatileOrganicCompounds};

        let values =
            SensorValues::from_manufacturer_specific_data(0x0499, e1(0x32, 0x00, 0xFD)).unwrap();
        assert_eq!(
            (values.voc_index(), values.nox_index()),
            (Some(306), Some(256)),
            "ruuvi-sensor-protocol decodes VOC and NOx correctly now: see the TODO on `air_indexes`",
        );
    }

    // Computed from the formula; Ruuvi publishes no test vectors.
    #[test]
    fn iaqs_values() {
        assert_eq!(iaqs(0.0, 420), 100);
        assert_eq!(iaqs(60.0, 420), 0);
        assert_eq!(iaqs(0.0, 2300), 0);
        assert_eq!(iaqs(6.0, 600), 86);
        assert_eq!(iaqs(11.2, 201), 81);
        assert_eq!(iaqs(11.4, 886), 69);
        assert_eq!(iaqs(100.0, 5000), 0);
    }

    #[test]
    fn format_5_has_no_air_quality() {
        let s = make_sensor(Some(20_000), Some(3000));
        assert_eq!(s.co2(), None);
        assert_eq!(s.pm2_5(), None);
        assert_eq!(s.voc(), None);
        assert_eq!(s.nox(), None);
        assert_eq!(s.luminosity(), None);
        assert_eq!(s.iaqs(), None);
        assert_eq!(s.calibrating(), None);
    }

    #[test]
    fn battery_low_none_when_battery_missing() {
        let s = make_sensor(Some(20_000), None);
        assert_eq!(s.battery_low(), None);
    }

    #[test]
    fn battery_low_none_when_temperature_missing() {
        let s = make_sensor(None, Some(2400));
        assert_eq!(s.battery_low(), None);
    }

    #[test]
    fn very_cold_battery_below_2v_is_low() {
        let s = make_sensor(Some(-25_000), Some(1999));
        assert_eq!(s.battery_low(), Some(true));
    }

    #[test]
    fn very_cold_battery_at_2v_is_not_low() {
        let s = make_sensor(Some(-25_000), Some(2000));
        assert_eq!(s.battery_low(), Some(false));
    }

    #[test]
    fn minus20_uses_2v_threshold_not_2_3v() {
        let s = make_sensor(Some(-20_000), Some(2200));
        assert_eq!(s.battery_low(), Some(false));
    }

    #[test]
    fn mid_cold_battery_below_2_3v_is_low() {
        let s = make_sensor(Some(-10_000), Some(2299));
        assert_eq!(s.battery_low(), Some(true));
    }

    #[test]
    fn mid_cold_battery_at_2_3v_is_not_low() {
        let s = make_sensor(Some(-10_000), Some(2300));
        assert_eq!(s.battery_low(), Some(false));
    }

    #[test]
    fn just_above_minus20_uses_stricter_2_3v_threshold() {
        let s = make_sensor(Some(-19_000), Some(2200));
        assert_eq!(s.battery_low(), Some(true));
    }

    #[test]
    fn warm_battery_below_2_5v_is_low() {
        let s = make_sensor(Some(20_000), Some(2499));
        assert_eq!(s.battery_low(), Some(true));
    }

    #[test]
    fn warm_battery_at_2_5v_is_not_low() {
        let s = make_sensor(Some(20_000), Some(2500));
        assert_eq!(s.battery_low(), Some(false));
    }

    #[test]
    fn zero_celsius_uses_2_5v_threshold() {
        let s = make_sensor(Some(0), Some(2499));
        assert_eq!(s.battery_low(), Some(true));
    }
}
