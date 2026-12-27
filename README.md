# Ruuvi2MQTT

Ruuvi2MQTT listens for the BLE broadcasts of
[RuuviTags](https://ruuvi.com/ruuvitag/) and
[Ruuvi Airs](https://ruuvi.com/air/) and publishes their readings over MQTT,
especially for [Home Assistant](https://www.home-assistant.io/) with
[MQTT Discovery](https://www.home-assistant.io/docs/mqtt/discovery/).

It has two parts:

- The app, documented here. It also publishes the tags' Home Assistant discovery
  configs.
- The [ESP32 firmware](./ruuvi2mqtt-esp32/), which publishes the readings but
  not the tags' discovery configs.

Many other projects bring Ruuvi tags into Home Assistant. This one runs on
several hosts and ESP32 boards side by side, to cover the tags that a single one
can't hear.

## Requirements

Release builds are for Linux on amd64, arm64 and armv7 (such as a Raspberry Pi),
with BlueZ. It also runs on macOS, for development. macOS hides the sender's MAC
address, so there the app only matches readings whose payload carries the full
MAC, such as data format 5. Other platforms that
[btleplug](https://github.com/deviceplug/btleplug) supports are untested.

## Usage

Prebuilt binaries are on the
[releases page](https://github.com/tmatilai/ruuvi2mqtt/releases), and container
images at `ghcr.io/tmatilai/ruuvi2mqtt`. The `main` tag is the image of the
newest commit on `main` that passed CI's checks and tests, not a release.

[ruuvi2mqtt.yaml.example](./ruuvi2mqtt.yaml.example) is an example configuration
file. The app reads `ruuvi2mqtt.yaml` from the working directory, or the file
given with `--config` or the `CONFIG_FILE` environment variable.
`--check-config` validates the configuration file and exits, without connecting
to MQTT or Bluetooth.

`MQTT_USER` and `MQTT_PASSWORD` override `mqtt.user` and `mqtt.password` in the
configuration file. An empty variable is an error. Leave a setting out of the
file to supply it only through the environment. A username works without a
password, but a password needs a username.

Example command to run in a Docker container:

```sh
docker run --name ruuvi2mqtt -d --restart=unless-stopped \
    -v /run/dbus/system_bus_socket:/run/dbus/system_bus_socket \
    -v "$PWD/ruuvi2mqtt.yaml:/ruuvi2mqtt.yaml" \
    ghcr.io/tmatilai/ruuvi2mqtt:v1.10.0 \
    --log-level=DEBUG
```

The container runs as uid 65534 (`nobody`), so the mounted configuration file
must be readable by that user, for example with `chown 65534 ruuvi2mqtt.yaml`.
The host needs BlueZ 5.51 or newer for non-root D-Bus access; on older hosts add
`--user 0`.

The app exits with an error when it loses Bluetooth, such as when the adapter
goes away or BlueZ restarts. Run it under something that restarts it, such as
systemd with `Restart=on-failure` or Docker with `--restart`.

### Verifying a release

The release tarballs and images have build attestations, and the releases are
immutable. Verify them with the GitHub CLI:

```sh
gh attestation verify x86_64-unknown-linux-gnu.tar.gz --repo tmatilai/ruuvi2mqtt
gh attestation verify oci://ghcr.io/tmatilai/ruuvi2mqtt:v<version> --repo tmatilai/ruuvi2mqtt
gh release verify v<version> --repo tmatilai/ruuvi2mqtt
```

### Ruuvi Air

Set `model: air` on the Air's device for the Air's Home Assistant sensors. The
app logs a warning if a device's `model` doesn't match its readings.

The Air advertises two data formats. E1 has PM1, PM2.5, PM4 and PM10, and needs
a Bluetooth 5 adapter that scans for extended advertisements, which not every
one does. Format 6 has only PM2.5. The app publishes format 6 only when it has
had no E1 from the Air for a minute. The ESP32 firmware receives E1 on every
chip but the original ESP32.

A publisher that receives only format 6 publishes too, so with several of them,
PM1, PM4 and PM10 may come and go. Give every instance that hears the Air a
Bluetooth 5 adapter.

The app computes `iaqs` from PM2.5 and CO2 with Ruuvi's formula, as the Air
doesn't advertise it.

### Status

Each instance publishes a retained status message to
`<base_topic>/status/<client_id>`. On connect it is
`{"state":"online","version":"<version> (<commit>)"}`. When the connection
drops, the broker replaces it with `{"state":"offline"}`. In Home Assistant,
each instance is a device with this status as a connectivity sensor.

### Diagnostics

Once a minute, each instance publishes its diagnostics to
`<base_topic>/diagnostics/<client_id>`, beside the
[ESP32 boards'](./ruuvi2mqtt-esp32/README.md#diagnostics):

```json
{
  "version": "1.8.0 (c43f162)",
  "client_id": "ruuvi2mqtt_host1",
  "adapter": "hci0: Example BT Adapter (1234:5678)",
  "uptime_s": 86400,
  "mqtt_reconnects": 0,
  "readings_published": 12,
  "readings_throttled": 30,
  "tags": { "aabbccddee01": { "rssi": -74, "readings": 46 } }
}
```

The counts are for the last minute. `mqtt_reconnects` counts from the start.
`tags` has each tag heard, with its strongest RSSI and its readings. BlueZ
passes on an advertisement only when its payload changed, so a tag can have
fewer readings than an ESP32 counts advertisements. BlueZ after 5.86 reports the
RSSI only when it changes by 8 dB or more. The instance's Home Assistant device
has diagnostic sensors for the adapter, the uptime, the MQTT reconnects and the
readings published. "Readings published" is disabled by default. Its "Tags
heard" sensor counts the tags, with `tags` as its attributes.

### Multiple instances

Several instances, and the [ESP32 firmware](./ruuvi2mqtt-esp32/), can hear the
same tags. Each instance subscribes to the readings, `<base_topic>/+`, so a
publish from any of them restarts the tag's `throttle` timer on all instances.
When the timer runs out, each instance holds its next reading for 0–700 ms: up
to 600 ms by signal strength, plus up to 100 ms of random jitter. The closest
instance usually publishes first, and the others see its message and skip
theirs. Instances with a similar signal take turns, and now and then both
publish. Each reading has a `publisher` field with the MQTT client ID of the
instance that sent it.

Use the same `throttle` on every instance. Different values work, but the
instance with the shortest one publishes every tag it hears.

An ESP32 doesn't throttle, and doesn't subscribe to the readings: it publishes
every tag it heard once per cycle. The cycle is `BLE_SCAN_DURATION` in the
continuous mode (60 s by default), and `BLE_SLEEP_DURATION` plus the awake time
in the deep-sleep mode. With a `throttle` below that, the tags it hears get two
messages per cycle, one from the ESP32 and one from an app instance. That is
harmless, but Home Assistant records a new state each time `publisher` changes,
as it is an attribute. To avoid it, set `throttle` above the ESP32's cycle. The
ESP32 then publishes the tags it hears, and the app instances fill in when it
misses one.

### ESP32 firmware releases

With `firmware.publish_releases: true`, the instance copies the
[ESP32 firmware's releases](./ruuvi2mqtt-esp32/README.md#the-releases-firmware)
to the broker. `firmware.publish_releases` is off by default, and an instance
without it makes no HTTP requests.

At the first connection and every 6 hours, the instance fetches
`esp32-manifest.json` from `firmware.manifest_url`, the latest release by
default. When the manifest's version differs from the retained one on the
broker, the instance downloads the images from the manifest's directory and
checks their sizes and SHA-256. It then publishes them retained, each image to
`<base_topic>/firmware/<chip>` and the manifest last to
`<base_topic>/firmware/manifest`. A failure is retried after 30 minutes. The
boards install the releases from
[Home Assistant](./ruuvi2mqtt-esp32/README.md#updates-from-home-assistant).

Several instances can publish to one broker. An MQTT client that subscribes to
`#` receives the images, about 1.5–1.9 MB each. The instance's MQTT user needs
to read `<base_topic>/firmware/manifest` and to publish to
`<base_topic>/firmware/+`. Unlike `<base_topic>/firmware/#`, that pattern
doesn't cover the boards' install commands, images and states.

## Development

`make setup` installs the tools for the app and the ESP32 firmware. Renovate
bumps the pinned versions, so re-run it after pulling. `make lint` also formats
the Markdown files with Prettier and checks their links, which needs Node.js,
and checks the spelling with typos. `make help` lists the other targets.

### Shell completion

`completions/` has Bash, fish and zsh completion for the Makefile variables and
their values, such as `make ota BOARD=<tab>`. Each Makefile's `.complete` target
prints a line `<name>=` per variable and `<name>=<value>` per value.

For Bash, source the file in `~/.bashrc` after bash-completion 2, which
completes the targets:

```sh
source <checkout>/completions/make-variables.bash
```

For fish, link the file into `conf.d`, not `completions`, where it would hide
fish's own make completion:

```sh
ln -s $PWD/completions/make-variables.fish ~/.config/fish/conf.d/
```

For zsh, source the file in `~/.zshrc` after `compinit`:

```sh
source <checkout>/completions/make-variables.zsh
```
