//! Checks the configuration in the environment variables and writes the
//! `config` partition's contents to a file, for `make flash` and
//! `make config`. With `--ota <dir>`, also writes what `make ota` and
//! `make publish-release` need to reach the board's broker. Runs on the
//! computer, not on the board.
//!
//! Usage: `ruuvi2mqtt-config <chip> <file> [--ota <dir>]`

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::ExitCode;

use ruuvi2mqtt_esp32::config::{self, Chip, Config};
use ruuvi2mqtt_esp32::ota;

const USAGE: &str = "Usage: ruuvi2mqtt-config <chip> <file> [--ota <dir>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (chip, file, ota_dir) = match args.as_slice() {
        [chip, file] => (chip, file, None),
        [chip, file, flag, dir] if flag == "--ota" => (chip, file, Some(dir)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match run(chip, file, ota_dir.map(Path::new)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(errors) => {
            for error in errors {
                eprintln!("Error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run(chip_name: &str, file: &str, ota_dir: Option<&Path>) -> Result<(), Vec<String>> {
    let chip = Chip::find(chip_name).ok_or_else(|| vec![format!("Unknown CHIP: {chip_name}")])?;

    let mut values: BTreeMap<String, String> = config::NAMES
        .iter()
        .filter_map(|&name| Some((name.to_string(), std::env::var(name).ok()?)))
        .collect();
    values.insert("CHIP".to_string(), chip.name.to_string());
    if let Some(path) = std::env::var("MQTT_CA_FILE").ok().filter(|p| !p.is_empty()) {
        let pem = std::fs::read_to_string(&path)
            .map_err(|e| vec![format!("Failed to read MQTT_CA_FILE ({path}): {e}")])?;
        values.insert("MQTT_CA".to_string(), pem);
    }

    let config = Config::parse(&values, chip)?;
    let bytes = config::encode(&values).map_err(|e| vec![e])?;
    std::fs::write(file, bytes).map_err(|e| vec![format!("Failed to write {file}: {e}")])?;
    eprintln!(
        "Configuration of {} ({}) in {file}",
        config.device_hostname, chip.name
    );
    if let Some(dir) = ota_dir {
        write_ota(&config, dir)
            .map_err(|e| vec![format!("Failed to write {}: {e}", dir.display())])?;
    }
    Ok(())
}

/// Writes `mosquitto_pub`, the client's options for the board's broker, for
/// `XDG_CONFIG_HOME=<dir>`: a file keeps the password off the command line.
/// `install` has the image topic, the install topic, the command and the base
/// topic, a line each.
fn write_ota(config: &Config, dir: &Path) -> std::io::Result<()> {
    let mut options = vec![
        format!("-h {}", config.mqtt_server),
        format!("-p {}", config.mqtt_port),
    ];
    if config.mqtt_tls {
        match std::env::var("MQTT_CA_FILE").ok().filter(|p| !p.is_empty()) {
            Some(path) => options.push(format!("--cafile {path}")),
            None => options.push("--tls-use-os-certs".to_string()),
        }
        if config.mqtt_tls_insecure {
            options.push("--insecure".to_string());
        }
    }
    if let Some(user) = &config.mqtt_user {
        options.push(format!("-u {user}"));
    }
    if let Some(password) = &config.mqtt_password {
        options.push(format!("-P {password}"));
    }
    std::fs::create_dir_all(dir)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dir.join("mosquitto_pub"))?;
    writeln!(file, "{}", options.join("\n"))?;

    let base = config.mqtt_base_topic.as_str();
    let client_id = config.mqtt_client_id.as_str();
    let image = ota::image_topic(base, client_id);
    let command = ota::Command {
        image: image.clone(),
    };
    let install = ota::install_topic(base, client_id);
    std::fs::write(
        dir.join("install"),
        format!("{image}\n{install}\n{}\n{base}\n", command.to_json()),
    )
}
