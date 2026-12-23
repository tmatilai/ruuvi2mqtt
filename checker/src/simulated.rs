//! Checks that the readings of simulated devices equal the values that the Air
//! simulator sends. A reading has no measurement sequence number, so it is
//! compared with every case.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::payload::{Model, Reading, client_id, printable};

/// Included as a file, because a dependency on the simulator's crate would also
/// build `embuild`, the ESP-IDF build tool.
#[path = "../../air-simulator/src/cases.rs"]
mod cases;

use cases::{AIR_CASES, Air, RUUVITAG_CASES, RuuviTag};

/// A reading's values by key, without the ones not available.
type Values = BTreeMap<String, Value>;

pub fn validate_reading(payload: &[u8], model: Model) -> Result<Reading, String> {
    let reading: Value =
        serde_json::from_slice(payload).map_err(|err| format!("not JSON: {err}"))?;
    let publisher = client_id(&reading["publisher"])
        .ok_or_else(|| format!("publisher: {}", reading["publisher"]))?;
    let Value::Object(fields) = &reading else {
        return Err(format!("not an object: {reading}"));
    };
    let values: Values = fields
        .iter()
        .filter(|(key, value)| *key != "publisher" && !value.is_null())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();

    let (case, e1, differences) = expected(model)
        .into_iter()
        .map(|(case, e1, expected)| (case, e1, differences(&values, &expected)))
        .min_by_key(|(_, _, differences)| differences.len())
        .expect("the simulator has cases");
    if !differences.is_empty() {
        return Err(format!(
            "not a simulated reading, nearest to case {case}: {}",
            differences.join(", ")
        ));
    }
    Ok(Reading {
        publisher: publisher.to_string(),
        e1,
    })
}

/// Returns the readings to expect from the simulator: (case, whether it is from
/// data format E1, values).
fn expected(model: Model) -> Vec<(usize, bool, Values)> {
    match model {
        Model::Tag => RUUVITAG_CASES
            .iter()
            .enumerate()
            .map(|(case, tag)| (case, false, ruuvitag(tag)))
            .collect(),
        Model::Air => AIR_CASES
            .iter()
            .enumerate()
            .flat_map(|(case, air)| [(case, true, e1(air)), (case, false, format_6(air))])
            .collect(),
    }
}

fn ruuvitag(tag: &RuuviTag) -> Values {
    values(json!({
        "temperature": tag.temperature,
        "humidity": tag.humidity,
        "pressure": tag.pressure.map(hectopascals),
        "battery": tag.battery,
        "battery_low": tag.battery.zip(tag.temperature).map(|(b, t)| battery_low(b, t)),
        "tx_power": tag.tx_power,
    }))
}

fn e1(air: &Air) -> Values {
    values(json!({
        "temperature": air.temperature,
        "humidity": air.humidity,
        "pressure": air.pressure.map(hectopascals),
        "pm1": air.pm1,
        "pm2_5": air.pm2_5,
        "pm4": air.pm4,
        "pm10": air.pm10,
        "co2": air.co2,
        "voc": air.voc,
        "nox": air.nox,
        "luminosity": air.luminosity,
        "iaqs": air.pm2_5.zip(air.co2).map(|(pm2_5, co2)| iaqs(pm2_5, co2)),
        "calibrating": air.calibrating,
    }))
}

/// Data format 6 has no PM1, PM4 or PM10, and rounds the luminosity more.
fn format_6(air: &Air) -> Values {
    e1(&Air {
        pm1: None,
        pm4: None,
        pm10: None,
        luminosity: air.luminosity.map(format_6_luminosity),
        ..*air
    })
}

fn values(values: Value) -> Values {
    let Value::Object(values) = values else {
        unreachable!("an object literal");
    };
    values
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .collect()
}

/// Lists the values that differ, such as `voc: 160, not 161`.
fn differences(values: &Values, expected: &Values) -> Vec<String> {
    let mut keys: Vec<&String> = values.keys().chain(expected.keys()).collect();
    keys.sort_unstable();
    keys.dedup();
    keys.into_iter()
        .filter(|key| !equal(values.get(*key), expected.get(*key)))
        .map(|key| {
            let text = |v: Option<&Value>| v.map_or_else(|| "null".into(), Value::to_string);
            let (value, expected) = (text(values.get(key)), text(expected.get(key)));
            printable(&format!("{key}: {value}, not {expected}"))
        })
        .collect()
}

/// Compares numbers as `f32`, the precision that the publishers calculate in.
fn equal(value: Option<&Value>, expected: Option<&Value>) -> bool {
    #[expect(clippy::cast_possible_truncation, reason = "f32 is the precision")]
    let number = |v: Option<&Value>| v.and_then(Value::as_f64).map(|v| v as f32);
    match (number(value), number(expected)) {
        (Some(value), Some(expected)) => value.to_bits() == expected.to_bits(),
        _ => value == expected,
    }
}

fn hectopascals(pascals: f64) -> f64 {
    pascals / 100.0
}

/// Mirrors the publishers' `battery_low`, which has the thresholds of the Ruuvi
/// Station app.
fn battery_low(battery: f64, temperature: f64) -> bool {
    let limit = if temperature <= -20.0 {
        2.0
    } else if temperature < 0.0 {
        2.3
    } else {
        2.5
    };
    battery < limit
}

/// Mirrors the publishers' `iaqs`, the indoor air quality score.
fn iaqs(pm2_5: f64, co2: f64) -> f64 {
    let pm2_5 = pm2_5.clamp(0.0, 60.0) / 60.0;
    let co2 = (co2.clamp(420.0, 2300.0) - 420.0) / 1880.0;
    (100.0 - 100.0 * pm2_5.hypot(co2)).clamp(0.0, 100.0).round()
}

/// Returns the luminosity as decoded from data format 6: the nearest of 254
/// steps on a log scale, rounded to 0.01 lx as in the decoder.
fn format_6_luminosity(lux: f64) -> f64 {
    let step = 65_536_f64.ln() / 254.0;
    let code = (lux.min(65_535.0).ln_1p() / step).round();
    ((code * step).exp_m1() * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLISHER: &str = r#""publisher":"ruuvi2mqtt_host1""#;

    fn validate(values: &str, model: Model) -> Result<Reading, String> {
        validate_reading(format!("{{{values},{PUBLISHER}}}").as_bytes(), model)
    }

    fn reading(e1: bool) -> Reading {
        Reading {
            publisher: "ruuvi2mqtt_host1".into(),
            e1,
        }
    }

    #[test]
    fn ruuvitag_readings_equal_a_case() {
        for values in [
            r#""temperature":24.3,"humidity":53.49,"pressure":1000.44,"battery":2.977,"battery_low":false,"tx_power":4"#,
            r#""temperature":-163.835,"humidity":0.0,"pressure":500.0,"battery":1.6,"battery_low":true,"tx_power":-40"#,
            r#""temperature":163.835,"humidity":163.835,"pressure":1155.34,"battery":3.646,"battery_low":false,"tx_power":20"#,
            r#""temperature":-19.995,"humidity":53.49,"pressure":1000.44,"battery":2.299,"battery_low":true,"tx_power":4"#,
            // The firmware leaves out a value that is not available. The app
            // publishes some as null.
            r#""humidity":53.49,"pressure":1000.44,"battery":2.977"#,
            r#""temperature":null"#,
        ] {
            assert_eq!(validate(values, Model::Tag), Ok(reading(false)), "{values}");
        }
    }

    #[test]
    fn air_readings_equal_a_case_in_either_format() {
        for (values, e1) in [
            (
                r#""temperature":21.0,"humidity":45.0,"pressure":1013.25,"co2":886,"pm1":11.0,"pm2_5":11.4,"pm4":11.5,"pm10":11.6,"voc":160,"nox":10,"luminosity":79.4,"iaqs":69,"calibrating":false"#,
                true,
            ),
            (
                r#""temperature":21.0,"humidity":45.0,"pressure":1013.25,"co2":886,"pm2_5":11.4,"voc":160,"nox":10,"luminosity":77.75,"iaqs":69,"calibrating":false"#,
                false,
            ),
            (
                r#""temperature":163.835,"humidity":100.0,"pressure":1155.34,"co2":65534,"pm2_5":6553.4,"voc":500,"nox":500,"luminosity":65535.0,"iaqs":0,"calibrating":true"#,
                false,
            ),
            (r#""pm1":12.3,"calibrating":true"#, true),
            (r#""calibrating":true"#, false),
        ] {
            assert_eq!(validate(values, Model::Air), Ok(reading(e1)), "{values}");
        }
    }

    #[test]
    fn a_wrong_value_is_invalid() {
        for (values, err) in [
            (
                r#""temperature":21.0,"humidity":45.0,"pressure":1013.25,"co2":886,"pm1":11.0,"pm2_5":11.4,"pm4":11.5,"pm10":11.6,"voc":498,"nox":498,"luminosity":79.4,"iaqs":69,"calibrating":false"#,
                "case 5: nox: 498, not 499.0",
            ),
            (
                r#""pm1":12.3,"voc":511,"calibrating":true"#,
                "case 12: voc: 511, not null",
            ),
            (r#""pm1":12.3"#, "case 12: calibrating: null, not true"),
        ] {
            assert_eq!(
                validate(values, Model::Air),
                Err(format!("not a simulated reading, nearest to {err}"))
            );
        }
        assert_eq!(
            validate(r#""x\ny":"\u009b""#, Model::Tag),
            Err(
                r#"not a simulated reading, nearest to case 12: x\ny: "\u{9b}", not null"#
                    .to_string()
            )
        );
    }

    #[test]
    fn needs_a_publisher() {
        assert_eq!(
            validate_reading(br#"{"temperature":24.3}"#, Model::Tag),
            Err("publisher: null".into())
        );
    }

    #[test]
    fn format_6_readings_never_equal_e1_readings() {
        let (e1, format_6): (Vec<_>, Vec<_>) =
            expected(Model::Air).into_iter().partition(|(_, e1, _)| *e1);
        for (a, _, e1) in &e1 {
            for (b, _, format_6) in &format_6 {
                assert!(!differences(e1, format_6).is_empty(), "{a} and {b}");
            }
        }
    }
}
