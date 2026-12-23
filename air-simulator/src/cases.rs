//! The values that the simulator sends, as cases that the measurement sequence
//! number selects. The checker includes this file to compare the published
//! readings with the cases, so the file can't use the rest of the crate or its
//! dependencies.
//!
//! Each value is a multiple of its data format's resolution, so that encoding
//! doesn't round it. The exception is the luminosity in data format 6. `None`
//! is "not available". The minimums and maximums are the ones that Ruuvi's
//! encoder clips to: <https://github.com/ruuvi/ruuvi.endpoints.c>.

/// The case changes every second. As 13 is a prime, readings published every N
/// seconds go through all the cases, unless N is a multiple of 13.
pub const CASES: usize = 13;

/// The values of one case of a Ruuvi Air.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    /// In °C.
    pub temperature: Option<f64>,
    /// In %.
    pub humidity: Option<f64>,
    /// In Pa.
    pub pressure: Option<f64>,
    /// In µg/m³.
    pub pm1: Option<f64>,
    pub pm2_5: Option<f64>,
    pub pm4: Option<f64>,
    pub pm10: Option<f64>,
    /// In ppm.
    pub co2: Option<f64>,
    /// Sensirion index.
    pub voc: Option<f64>,
    pub nox: Option<f64>,
    /// In lx.
    pub luminosity: Option<f64>,
    pub calibrating: bool,
}

/// The values of one case of a `RuuviTag`. The acceleration and the movement
/// counter are not here, as no publisher publishes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RuuviTag {
    /// In °C.
    pub temperature: Option<f64>,
    /// In %.
    pub humidity: Option<f64>,
    /// In Pa.
    pub pressure: Option<f64>,
    /// In V.
    pub battery: Option<f64>,
    /// In dBm.
    pub tx_power: Option<f64>,
}

/// The values of the Air firmware's mock build (`src/sensors.c`).
const AIR: Air = Air {
    temperature: Some(21.0),
    humidity: Some(45.0),
    pressure: Some(101_325.0),
    pm1: Some(11.0),
    pm2_5: Some(11.4),
    pm4: Some(11.5),
    pm10: Some(11.6),
    co2: Some(886.0),
    voc: Some(160.0),
    nox: Some(10.0),
    luminosity: Some(79.4),
    calibrating: false,
};

pub const AIR_CASES: [Air; CASES] = [
    AIR,
    // The minimums.
    Air {
        temperature: Some(-163.835),
        humidity: Some(0.0),
        pressure: Some(50_000.0),
        pm1: Some(0.0),
        pm2_5: Some(0.0),
        pm4: Some(0.0),
        pm10: Some(0.0),
        co2: Some(0.0),
        voc: Some(0.0),
        nox: Some(0.0),
        luminosity: Some(0.0),
        calibrating: false,
    },
    // The maximums.
    Air {
        temperature: Some(163.835),
        humidity: Some(100.0),
        pressure: Some(115_534.0),
        pm1: Some(6553.4),
        pm2_5: Some(6553.4),
        pm4: Some(6553.4),
        pm10: Some(6553.4),
        co2: Some(65_534.0),
        voc: Some(500.0),
        nox: Some(500.0),
        luminosity: Some(144_284.0),
        calibrating: true,
    },
    // The smallest steps. A VOC or NOx index of 1 sets only its bit 0, which is
    // in the flags byte.
    Air {
        temperature: Some(-0.005),
        humidity: Some(0.0025),
        pressure: Some(50_001.0),
        pm1: Some(0.1),
        pm2_5: Some(0.2),
        pm4: Some(0.3),
        pm10: Some(0.4),
        co2: Some(1.0),
        voc: Some(1.0),
        nox: Some(1.0),
        luminosity: Some(0.01),
        calibrating: true,
    },
    // Values whose bytes differ, so that swapped bytes show. An odd VOC index
    // and an even NOx index.
    Air {
        temperature: Some(-12.345),
        humidity: Some(67.8925),
        pressure: Some(98_765.0),
        pm1: Some(30.1),
        pm2_5: Some(35.2),
        pm4: Some(121.3),
        pm10: Some(455.4),
        co2: Some(1500.0),
        voc: Some(301.0),
        nox: Some(258.0),
        luminosity: Some(13_027.31),
        calibrating: false,
    },
    // An even VOC index and an odd NOx index.
    Air {
        voc: Some(498.0),
        nox: Some(499.0),
        ..AIR
    },
    // Each value not available.
    Air {
        temperature: None,
        pm1: None,
        ..AIR
    },
    Air {
        humidity: None,
        pm2_5: None,
        ..AIR
    },
    Air {
        pressure: None,
        pm4: None,
        ..AIR
    },
    Air {
        co2: None,
        pm10: None,
        ..AIR
    },
    Air {
        voc: None,
        luminosity: None,
        ..AIR
    },
    Air { nox: None, ..AIR },
    // Only PM1 available. Without it, the E1 and format 6 readings would be
    // equal.
    Air {
        temperature: None,
        humidity: None,
        pressure: None,
        pm1: Some(12.3),
        pm2_5: None,
        pm4: None,
        pm10: None,
        co2: None,
        voc: None,
        nox: None,
        luminosity: None,
        calibrating: true,
    },
];

/// The values of Ruuvi's valid test vector of data format 5.
const RUUVITAG: RuuviTag = RuuviTag {
    temperature: Some(24.3),
    humidity: Some(53.49),
    pressure: Some(100_044.0),
    battery: Some(2.977),
    tx_power: Some(4.0),
};

pub const RUUVITAG_CASES: [RuuviTag; CASES] = [
    RUUVITAG,
    // The minimums.
    RuuviTag {
        temperature: Some(-163.835),
        humidity: Some(0.0),
        pressure: Some(50_000.0),
        battery: Some(1.6),
        tx_power: Some(-40.0),
    },
    // The maximums. Ruuvi's encoder clips data format 5's humidity only to
    // what fits in the field.
    RuuviTag {
        temperature: Some(163.835),
        humidity: Some(163.835),
        pressure: Some(115_534.0),
        battery: Some(3.646),
        tx_power: Some(20.0),
    },
    // Both sides of each low battery threshold: 2.5 V at 0 °C and above, 2.3 V
    // below 0 °C, and 2.0 V at −20 °C and below.
    RuuviTag {
        temperature: Some(0.0),
        battery: Some(2.499),
        ..RUUVITAG
    },
    RuuviTag {
        temperature: Some(0.0),
        battery: Some(2.5),
        ..RUUVITAG
    },
    RuuviTag {
        temperature: Some(-0.005),
        battery: Some(2.3),
        ..RUUVITAG
    },
    RuuviTag {
        temperature: Some(-19.995),
        battery: Some(2.299),
        ..RUUVITAG
    },
    RuuviTag {
        temperature: Some(-20.0),
        battery: Some(1.999),
        ..RUUVITAG
    },
    RuuviTag {
        temperature: Some(-20.0),
        battery: Some(2.0),
        ..RUUVITAG
    },
    // Each value not available. The first of these is a RuuviTag without the
    // humidity and pressure sensor.
    RuuviTag {
        humidity: None,
        pressure: None,
        ..RUUVITAG
    },
    RuuviTag {
        temperature: None,
        tx_power: None,
        ..RUUVITAG
    },
    RuuviTag {
        humidity: None,
        battery: None,
        ..RUUVITAG
    },
    RuuviTag {
        temperature: None,
        humidity: None,
        pressure: None,
        battery: None,
        tx_power: None,
    },
];
