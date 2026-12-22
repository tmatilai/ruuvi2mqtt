# ruuvi2mqtt-esp32

ESP32 firmware that scans for Ruuvi BLE advertisements and publishes JSON
readings over Wi-Fi to an MQTT broker. The topics and payloads are the same as
the `ruuvi2mqtt` app's.

By default, the firmware scans BLE all the time and stays connected to Wi-Fi and
MQTT. A cycle is one scan, which lasts `BLE_SCAN_DURATION` (60 s by default). As
the next scan runs, the board publishes each tag heard in the cycle once, with
its latest reading.

`BLE_SCAN_MODE=deep-sleep` saves power by running one cycle per wake. The board
scans BLE while it connects to Wi-Fi, publishes the latest reading of each tag
it heard, and then deep sleeps with the CPU, the radios and the main RAM powered
off. On wake, the chip reboots. With the defaults, a 5 s scan and a 60 s sleep,
the board is awake about 7 s of each 67 s cycle. That draws roughly a tenth of
the current of staying awake.

After the first connection, the firmware caches the Wi-Fi channel and BSSID in
NVS flash. Later boots connect without scanning all channels, which saves a few
seconds per cycle. A static IP also skips DHCP.

In the continuous mode, the board roams between the network's access points.
After a drop, it retries the access point it was on, then reconnects to the
strongest one. Below −70 dBm, it scans the network and switches to an access
point at least 8 dB stronger. A scan takes about 5 s, and BLE hears little
meanwhile. If none is stronger, it scans again every 10 minutes while the link
stays weak.

Unlike the app, the firmware doesn't throttle: each cycle publishes every tag it
heard. See [Multiple instances](../README.md#multiple-instances) for running it
beside app instances.

Each cycle also publishes [diagnostics](#diagnostics). In the continuous mode,
the board serves a [status page](#status-page) for finding a good spot for it.

The firmware does **not** publish the tags' Home Assistant discovery configs.
For Home Assistant to know the tags, run at least one instance of the
[`ruuvi2mqtt`](../README.md) app on the same broker. The app publishes the
configs, with the names, units and entity types, and keeps them retained. The
board publishes [its own](#home-assistant).

## Supported chips

The default target is **ESP32-C6**. The `CHIP` Makefile variable selects another
chip:

| Chip     | Architecture | `CHIP` value        |
| -------- | ------------ | ------------------- |
| ESP32    | Xtensa       | `esp32`             |
| ESP32-C3 | RISC-V       | `esp32c3`           |
| ESP32-C5 | RISC-V       | `esp32c5`           |
| ESP32-C6 | RISC-V       | `esp32c6` (default) |
| ESP32-S3 | Xtensa       | `esp32s3`           |

Each chip builds in its own target directory, `target/<chip>/`, unless
`CARGO_TARGET_DIR` is set.

## Setup

Install the toolchains and tools:

```sh
make setup
```

This installs the pinned versions of `ldproxy`, `espflash`, `espup`, and the
Xtensa Rust toolchain. Renovate bumps the pins in the `Makefile`, so re-run it
after pulling.

`make flash` also signs the image with `espsecure` and writes it with `esptool`,
both from the Python environment that the first build installs for ESP-IDF.
`make ota` needs `mosquitto_pub`, from Homebrew's `mosquitto` or Debian's
`mosquitto-clients`.

## Configuration

Environment variables set the configuration. `make flash` checks it and writes
it to the board's `config` partition, so every board of a chip runs the same
firmware image. `make config` writes only the configuration.

### Required

| Variable      | App YAML equivalent | Description                                          |
| ------------- | ------------------- | ---------------------------------------------------- |
| `WIFI_SSID`   | —                   | Wi-Fi SSID                                           |
| `WIFI_PASS`   | —                   | Wi-Fi password: 8 to 63 characters, or 64 hex digits |
| `MQTT_SERVER` | `mqtt.server`       | MQTT broker hostname or IP                           |

### Optional

| Variable             | App YAML equivalent | Default              | Description                                                                                                                                                                                                                      |
| -------------------- | ------------------- | -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `WIFI_OPEN`          | —                   | `false`              | Set to `true` for an open network, without `WIFI_PASS`. The board then joins any access point that has the SSID                                                                                                                  |
| `WIFI_IP`            | —                   | _(DHCP)_             | Static IP address, such as `192.168.1.50`                                                                                                                                                                                        |
| `WIFI_GATEWAY`       | —                   | —                    | Gateway (required when `WIFI_IP` is set)                                                                                                                                                                                         |
| `WIFI_NETMASK`       | —                   | `255.255.255.0`      | Subnet mask for static IP                                                                                                                                                                                                        |
| `WIFI_DNS`           | —                   | _gateway_            | DNS server for static IP                                                                                                                                                                                                         |
| `WIFI_BAND`          | —                   | _(both)_             | Dual-band chips only (ESP32-C5): `2.4` or `5` GHz. On the C5, a full scan of 2.4 GHz takes about 2.5 s, of both bands about 25 s                                                                                                 |
| `DEVICE_HOSTNAME`    | —                   | `ruuvi2mqtt-esp32`   | Hostname for DHCP and mDNS, and the default MQTT client ID                                                                                                                                                                       |
| `MQTT_PORT`          | `mqtt.port`         | `1883` / `8883`      | MQTT broker port (default depends on TLS)                                                                                                                                                                                        |
| `MQTT_TLS`           | `mqtt.tls`          | `false`              | Set to `true` to enable TLS (`mqtts://`)                                                                                                                                                                                         |
| `MQTT_CA_FILE`       | `mqtt.ca_file`      | —                    | Path to a PEM CA cert, written to the `config` partition. Without it, the firmware trusts the common CAs of ESP-IDF's bundle, which sign most public servers                                                                     |
| `MQTT_TLS_INSECURE`  | `mqtt.tls_insecure` | `false`              | Set to `true` to skip the certificate's hostname check. The app's `mqtt.tls_insecure` skips the whole verification                                                                                                               |
| `MQTT_CLIENT_ID`     | `mqtt.client_id`    | _hostname_           | MQTT client ID, also sent as `publisher` in each reading                                                                                                                                                                         |
| `MQTT_USER`          | `mqtt.user`         | _(anonymous)_        | MQTT username                                                                                                                                                                                                                    |
| `MQTT_PASSWORD`      | `mqtt.password`     | _(no password)_      | MQTT password. Requires `MQTT_USER`                                                                                                                                                                                              |
| `MQTT_BASE_TOPIC`    | `mqtt.base_topic`   | `ruuvi2mqtt`         | Topic prefix                                                                                                                                                                                                                     |
| `BLE_SCAN_MODE`      | —                   | `continuous`         | `continuous` scans all the time. `deep-sleep` scans while Wi-Fi connects, then deep sleeps                                                                                                                                       |
| `BLE_SCAN_DURATION`  | —                   | `60` / `5`           | BLE scan length in seconds. In the continuous mode, this is the cycle. In the deep-sleep mode, set it close to the Wi-Fi and MQTT connect time in the boot log, and at least 3                                                   |
| `BLE_SLEEP_DURATION` | —                   | `60`                 | Deep sleep between cycles in seconds. In the continuous mode, how long the board waits awake after a failure before it restarts. After a cycle timeout, it waits a cycle longer and restarts only if no cycle succeeds meanwhile |
| `USB_STAY_AWAKE`     | —                   | `true`               | Deep-sleep mode only: `false` deep sleeps even with a computer on USB. See [Build & flash](#build--flash)                                                                                                                        |
| `ANTENNA`            | —                   | _(unset)_            | Seeed XIAO ESP32-C6 only, and needed there: `internal` or `external` antenna. See [Antenna](#antenna)                                                                                                                            |
| `BATTERY`            | —                   | _(unset)_            | `max17048` or `m5pm1`. See [Battery](#battery)                                                                                                                                                                                   |
| `BATTERY_SDA`        | —                   | —                    | Battery gauge's I2C data pin. Required with `BATTERY`                                                                                                                                                                            |
| `BATTERY_SCL`        | —                   | —                    | Battery gauge's I2C clock pin. Required with `BATTERY`                                                                                                                                                                           |
| `BATTERY_POWER_GPIO` | —                   | —                    | Pin that powers the battery gauge's I2C bus when high                                                                                                                                                                            |
| `LED_MODE`           | —                   | `on` with `LED_GPIO` | `on`, `errors` or `off`. Without `LED_GPIO`, the LED is left alone. See [LED](#led)                                                                                                                                              |
| `LED_TYPE`           | —                   | `ws2812`             | `ws2812` or `gpio`                                                                                                                                                                                                               |
| `LED_ACTIVE_LOW`     | —                   | `false`              | `true` for a `gpio` LED that lights when its pin is low                                                                                                                                                                          |
| `LED_GPIO`           | —                   | —                    | LED pin number. Required with `LED_MODE`                                                                                                                                                                                         |
| `LED_POWER_GPIO`     | —                   | —                    | Pin that powers the LED when high                                                                                                                                                                                                |
| `LED_COLOR`          | —                   | `000020`             | WS2812 color as hex `RRGGBB`. Low values keep it dim                                                                                                                                                                             |
| `BUTTON_GPIO`        | —                   | —                    | Button pin number. Requires `LED_GPIO`. See [Button](#button)                                                                                                                                                                    |
| `LOG_LEVEL`          | —                   | `info`               | Log level for the firmware's own code. Library code logs at `info` at most                                                                                                                                                       |

These can be set in the environment, in `.envrc` (with direnv), or in per-board
configuration files (see below). [boards.md](boards.md) lists the settings of
known boards.

`make flash` and `make config` fail on an empty `WIFI_SSID`, `WIFI_PASS`,
`MQTT_SERVER`, `MQTT_USER` or `MQTT_PASSWORD`, as it is more likely a failed
secret lookup than a choice. For the other variables, empty means the default.

#### LED

With `LED_MODE=on`, the LED breathes dimly every 6 s in the continuous mode, to
show that the board runs. In the deep-sleep mode, the LED lights dimly while the
board is awake.

On a failure, the LED blinks twice every 3 s instead, at half brightness and in
red on a WS2812. The blinks go on while Wi-Fi is down, and until a cycle has
published its readings and scanned without errors. In the deep-sleep mode, a
failed cycle sleeps right away, so the blinks show in the next wake. `errors`
keeps the LED dark except for the blinks, for rooms where a glow would disturb.

#### Button

`BUTTON_GPIO` names a button that pulls its pin low when pressed, such as the
BOOT button. [boards.md](boards.md) lists the known boards' buttons. The LED
shows what the button does, so `BUTTON_GPIO` needs `LED_GPIO`.

- A click shows the status for 10 s: the worse of the
  [status page](#status-page)'s Wi-Fi and publishing grades. The LED blinks once
  for good, twice for fair and three times for poor. A WS2812 blinks in green,
  yellow or red. A click works in every `LED_MODE`, `off` too.
- A 2 s hold switches the LED between `on` and dark. Dark is `errors` when
  `LED_MODE` is `on`, and `LED_MODE` otherwise. The LED flashes when the hold is
  long enough, then shows the new mode until the release. The board keeps the
  choice in NVS flash, so the choice survives a restart and a reflash.
- A 10 s hold, until the LED blinks fast, drops the choice. The LED then follows
  `LED_MODE` again.

In the deep-sleep mode, the button works only while a cycle runs. The publishing
grade counts only the previous cycle's failure, and Wi-Fi counts once the cycle
has connected it.

#### Antenna

The Seeed XIAO ESP32-C6 has an RF switch between its ceramic antenna and a U.FL
connector ([Seeed wiki][xiao-c6]). `ANTENNA` selects one. The switch is powered
off in deep sleep, since it draws more than the chip does.

Without `ANTENNA`, the firmware doesn't touch the switch. It then gets no power,
and the XIAO hears little on Wi-Fi and BLE, so set `ANTENNA` on every XIAO.
Other boards use those pins for other things, so `make flash` and `make config`
fail if `ANTENNA` is set for any chip but the ESP32-C6.

[xiao-c6]: https://wiki.seeedstudio.com/xiao_esp32c6_getting_started/

#### Battery

`BATTERY` names the battery gauge. The firmware reads it each cycle.
`BATTERY_SDA` and `BATTERY_SCL` are its I2C pins.

- `max17048`: the MAX17048 fuel gauge. It reports the voltage, the level and the
  level's rate of change. Without a battery, its readings are wrong.
- `m5pm1`: M5Stack's M5PM1 power chip. It reports the voltage, and whether USB
  powers the board. It has no charging status, so on USB the battery counts as
  full from 4.15 V, also while the charger tops it up.

Some boards power the I2C bus from a pin. Set it with `BATTERY_POWER_GPIO`. The
firmware turns it on for the read and off afterwards. If `LED_POWER_GPIO` is the
same pin, it stays on.

## Board configuration

For a single board, set the required variables in the environment and run
`make flash`. No registration is needed, as auto-detection runs only when
`boards/boards.conf` exists. For a chip other than the default:

```sh
make flash CHIP=esp32
```

### Managing multiple boards

With several boards, each one gets its own configuration file, and the Makefile
finds the attached board by its MAC address.

**Register a board** by attaching it and running:

```sh
make register BOARD=kitchen
```

This records the board's MAC address in `boards/boards.conf` and creates a
`boards/kitchen.mk` file from the template. Edit the `.mk` file to set the
board's own settings, such as the static IP, the hostname and the chip. With
several boards attached, choose one with `ESPFLASH_PORT=<port>`.

**List the attached boards** with `make boards`:

```text
PORT                     USB    MAC               BOARD
/dev/cu.usbmodem1101     native aa:bb:cc:dd:ee:f0 kitchen
/dev/cu.usbserial-210    uart   aa:bb:cc:dd:ee:f1 garage
```

`native` is the chip's own USB port, `uart` a USB-UART bridge. A board on its
own port reports its MAC as the USB serial number. For a board behind a bridge,
`make register` records the bridge's serial number. Registered boards are found
without touching them. An unknown board behind a bridge is identified with
`espflash board-info`, which resets it. That happens in `make boards` and in
auto-detection, and when looking for a board registered without the serial
number. Run `make register` again to record the serial number.

**Auto-detection:** `make flash` (or `all`, `build`, `lint`, `config`,
`monitor`, `log`) without `BOARD` identifies the attached board and loads its
`.mk` file. With several boards attached, it lists them and asks for `BOARD`. A
target that talks to the board finds its port from `BOARD`, and never uses
another board.

```sh
make flash BOARD=kitchen                  # flash the board named kitchen
make flash BOARD=                         # skip auto-detection, use env vars only
make flash ESPFLASH_PORT=/dev/cu.usbserial-210   # the board on this port
```

The Makefile waits up to `WAIT` seconds (default 75) for a sleeping board to
wake.

> The boards' config files are git-ignored. Only the examples are committed.

## Build & flash

```sh
make flash               # build and flash the firmware and the configuration (the first build compiles ESP-IDF, so it is slow)
make config              # write only the configuration
make flash REF=main      # flash a CI run's artifact instead, see Firmware from GitHub
make flash monitor       # build, flash, and open the serial monitor
make ota BOARD=kitchen   # build and install the firmware over MQTT, see OTA updates
make ota BOARD=kitchen REF=pull/123   # install a CI run's artifact instead
make ota BOARD=kitchen REF=v1.10.0    # install a release instead
make image               # build and sign the image only
make build               # build only
make monitor             # open the interactive serial monitor
make log SECS=70         # print the serial output for 70 s, without prompts
```

All but `make monitor` run without prompts, so scripts and agents can use them.

In the deep-sleep mode, deep sleep turns off the USB port built into the
ESP32-C3, -C5, -C6, and -S3. While a computer is connected to that port, the
board waits awake between cycles and restarts instead, so it can be flashed and
monitored at any time. A charger or power bank doesn't count. A port behind a
USB-UART bridge, as on ESP32 boards and the DevKitC's UART port, stays up in
deep sleep. `USB_STAY_AWAKE=false` deep sleeps anyway, for example to measure
the sleep current.

All available targets:

```sh
make help
```

For the completion of the variables, such as `BOARD`, see
[Shell completion](../README.md#shell-completion).

## OTA updates

`make ota BOARD=<name>` builds the firmware, signs it, and installs it on the
board over MQTT. The board installs only an image signed with a key that signed
the image it runs, so it trusts the key of its last `make flash`.

### The signing key

`make flash`, `make image` and `make ota` sign the image with an RSA-3072 key.
Create one with OpenSSL:

```sh
openssl genrsa -out signing-key.pem 3072
```

Set one of these:

- `SIGNING_KEY`: the path of the key.
- `SIGNING_KEY_CMD`: a command that prints the key, such as a password manager's
  CLI: `pass show esp32/signing-key`. The key goes through a pipe, not a file.

The releases' images, `ruuvi2mqtt-esp32-<chip>.bin`, are signed with the
project's key. A board signed with another key rejects them.

### Installing

`make ota` connects to the board's broker with the board's `MQTT_*` settings,
and publishes two retained messages:

- The signed image, to `<base_topic>/firmware/board/<client_id>`.
- The install command, `{"image": "<base_topic>/firmware/board/<client_id>"}`,
  to `<base_topic>/firmware/install/<client_id>`.

The board subscribes to its install command. After a successful cycle, it
subscribes to the image, writes it to its other app partition as it arrives,
checks the signature, and restarts into the new image. A board in the deep-sleep
mode installs on its next wake. A board in the continuous mode first stops its
status page and BLE, because the ESP32-C5 has too little heap for TLS beside
them. After an install or a failure, the board clears both messages, so that it
doesn't install the image again and the broker doesn't keep it. It installs
older images too, but skips the one that it runs.

The board's MQTT user needs to read `<base_topic>/firmware/#`, and to publish to
`<base_topic>/firmware/install/+`, `<base_topic>/firmware/board/+` and
`<base_topic>/firmware/state/+`. Without write access, the board can't clear the
messages and receives the image again at every connect. The password is in
`target/<chip>/ota/mosquitto_pub` only while `make ota` runs. Don't give the
board's user write access to `<base_topic>/firmware/+`: anyone who reads the
password from the board's flash could then replace the release images that all
the boards install.

The app instances on the broker need ruuvi2mqtt 1.9.0 or newer. The image
disconnects older ones.

A board that takes no OTA updates, such as one that runs older firmware, never
clears the messages. Clear them with `mosquitto_pub -r -n -t <topic>`.

### Firmware from GitHub

`make ota BOARD=<name> REF=<ref>` and `make flash BOARD=<name> REF=<ref>` take
the firmware artifact of a pushed commit's CI run instead of building it, and
sign it on the computer, so CI holds no key. They need the GitHub CLI, `gh`.

`<ref>` is resolved by the checkout's git, such as `HEAD`, a branch, a tag or a
SHA, and else by GitHub. `pull/<n>` names a pull request's head. A fork's pull
request is refused, since CI can't run on the fork's branch. `REF=` takes the
commit's newest CI run of a push or a manual run (`workflow_dispatch`). A pull
request's run builds the merge with the base branch, so `REF=` doesn't take it.
If the commit has no such run and is the head of a pushed branch, `REF=` starts
a manual run on the branch. A CI run that didn't succeed is refused too.

A version tag, such as `REF=v1.10.0`, takes the
[release's firmware](#the-releases-firmware) instead, and checks its signature
against `release-public-key.pem`.

`make flash REF=` also writes the downloaded bootloader and partition table,
with the checkout's configuration of the board. It needs Rust and jq, and
esptool and espsecure from an ESP-IDF build or `pip install esptool`, but not
the ESP toolchain.

The `firmware-<chip>` artifact holds the unsigned image `firmware-unsigned.bin`,
ESP-IDF's bootloader `bootloader.bin`, the partition table `partitions.bin` and
its source `partitions.csv`, the ELF, the build's `sdkconfig.h`, and
`flash.json`, which has the offsets and sizes that the
[releases' manifest](#the-releases-firmware) lists. GitHub deletes it after 30
days.

### The releases' firmware

Each release from 1.10.0 has, per chip:

- `ruuvi2mqtt-esp32-<chip>.bin`: the image, signed with the project's key.
- `ruuvi2mqtt-esp32-<chip>-bootloader.bin`: ESP-IDF's bootloader.
- `ruuvi2mqtt-esp32-<chip>-partitions.bin`: the partition table.

`esp32-manifest.json` lists the version and, per chip, each file's name, size
and SHA-256, the offsets of the bootloader and the partition table, and each
partition's offset and size, in bytes.

To flash a board, write the bootloader and the partition table at their offsets
and the image to `ota_0`, and erase `otadata`, so that the board boots `ota_0`.
The board's configuration goes to `config`, which `make flash` writes.

The app copies each new release's images and manifest to the broker with
[`firmware.publish_releases`](../README.md#esp32-firmware-releases).
`make publish-release BOARD=<name>` does the same once, for the latest release
or `RELEASE=v<version>`. It connects with the board's `MQTT_*` settings, as
`make ota` does, and needs curl and jq. Its MQTT user needs to publish to
`<base_topic>/firmware/+`. Set `MQTT_USER` and `MQTT_PASSWORD` to such a user,
not the board's ([Installing](#installing)).

### Updates from Home Assistant

A board that runs an image signed with the project's key has a Firmware `update`
entity in Home Assistant. Its latest version is the `version` in
`<base_topic>/firmware/manifest`. **Install** publishes
`{"image": "<base_topic>/firmware/<chip>"}` as the board's install command. The
board then [installs](#installing) the release image, but leaves it on the
broker for the other boards.

The board publishes the entity's state, retained, to
`<base_topic>/firmware/state/<client_id>`:

```json
{
  "installed_version": "1.11.0-dev+83e48fb",
  "in_progress": true,
  "update_percentage": 40,
  "release_summary": ""
}
```

`installed_version` has the commit as build metadata, which Home Assistant
ignores. After a failed install, `release_summary` has the error.

Home Assistant's MQTT user needs to read `<base_topic>/firmware/manifest` and
`<base_topic>/firmware/state/+`, and to publish to
`<base_topic>/firmware/install/+`.

### Rollback

The bootloader keeps a new image once the image has completed a successful
cycle. A reset before that, such as the cycle timeout's restart or the deep
sleep after a failed cycle, boots the previous image again. So a broker that is
down at the first wake also reverts the update. The board then logs
`The image in ota_<n> failed and was rolled back` at every boot until the next
install. `make flash` writes ESP-IDF's bootloader, which does the rollback,
instead of espflash's.

The original ESP32 takes no OTA updates: it supports the signature scheme only
from chip revision 3, and the image would not boot on an older chip.
`make flash` doesn't sign its image.

## Status page

In the continuous mode, the board serves a page on `http://<hostname>.local/`
(mDNS, with `DEVICE_HOSTNAME`), or on its IP address. The page shows whether the
board's spot is good. Put the board there and open the page on a phone. It
updates every 2 s, and the top says when the board hasn't answered for 6 s.

The top says _Good_, _Fair_ or _Poor spot_ and lists what isn't good:

- **Wi-Fi:** the access point's RSSI. Good from −67 dBm, fair to −75 dBm, poor
  below that. A drop since boot makes it fair at best.
- **Publishing:** fair until the first cycle, poor while the last cycle failed,
  and fair while any cycle since boot did.
- **The target tags:** tap a tag to mark it as one the spot should cover. The
  phone remembers them. A tag is graded by its mean RSSI over the last minute
  (good from −80 dBm, fair to −90 dBm), and by its reports per minute (good from
  10, fair from 3). One not heard is poor. For the first 20 s after boot, the
  rates are left out, and a tag not heard yet is fair.

Without targets, only Wi-Fi and publishing count. Each tag shows its mean RSSI,
the minute's range and its reports per minute. The names come from the Home
Assistant discovery configs that the app keeps retained on the broker. A tag
without a config shows its MAC.

With `BATTERY`, the page also shows the [battery](#battery), and whether it is
charging, full or draining. If the gauge gives no level, the page estimates one
from the voltage, but only on battery power, since charging raises the voltage.
The battery is fair below 20 % and poor below 10 %, unless it is charging. It
doesn't count in the verdict.

`/api/status` returns the same data as JSON, for scripts. `?tags=<mac>,<mac>`
sets the targets, with the MACs written as in the topics.

```json
{
  "hostname": "ruuvi2mqtt-kitchen",
  "firmware": "ruuvi2mqtt-esp32 1.6.1-dev (4518da5)",
  "antenna": "internal",
  "uptime_s": 754,
  "window_s": 60,
  "measuring": false,
  "verdict": "fair",
  "problems": [{ "grade": "fair", "text": "Bedroom: -86 dBm" }],
  "wifi": { "rssi": -61, "channel": 6, "drops": 0, "grade": "good" },
  "publishing": { "cycles": 12, "failed": 0, "grade": "good" },
  "battery": {
    "mv": 3900,
    "level": 81.5,
    "rate": -1.0,
    "state": "discharging",
    "grade": "good"
  },
  "tags": [
    {
      "mac": "aabbccddee01",
      "name": "Bedroom",
      "target": true,
      "reports_per_min": 38,
      "rssi": -86,
      "rssi_min": -93,
      "rssi_max": -81,
      "last_heard_s": 1,
      "grade": "fair"
    }
  ]
}
```

## Status

In the continuous mode, the board keeps a
[status like the app's](../README.md#status) on
`<base_topic>/status/<client_id>`. The deep-sleep mode has none, and deletes the
one that the continuous mode left.

## Home Assistant

The board is a device in Home Assistant, with sensors from its
[diagnostics](#diagnostics). In the continuous mode, its [status](#status) is a
connectivity sensor, and the device links to the status page. In the deep-sleep
mode, the sensors expire after three cycles without diagnostics. The "Tags
heard" sensor counts the cycle's tags, with `tags` as its attributes. With
`BATTERY`, the battery has sensors too. All the entities are diagnostic, except
the [`update` entity](#updates-from-home-assistant). "Access point", "Free heap"
and, with a battery level, "Battery voltage" are disabled by default.

## Diagnostics

Each cycle ends with a message on `<base_topic>/diagnostics/<hostname>`, with
`DEVICE_HOSTNAME` as the hostname. It shows what the board heard and when, so a
missed tag can be traced to range or to the radio.

```json
{
  "firmware": "ruuvi2mqtt-esp32 1.5.2-dev (c43f162)",
  "client_id": "ruuvi2mqtt-kitchen",
  "chip": "esp32c6",
  "cycle": 42,
  "cycles_failed": 1,
  "uptime_s": 5,
  "settings": {
    "scan_mode": "deep-sleep",
    "scan_duration": 5,
    "antenna": "external"
  },
  "wifi_rssi": -61,
  "wifi_channel": 6,
  "wifi_bssid": "021122334455",
  "wifi_cache": "hit",
  "free_heap": 151000,
  "min_free_heap": 98000,
  "largest_free_block": 72000,
  "battery": { "mv": 3900, "level": 81.5, "rate": -1.0 },
  "scan_start_ms": 180,
  "scan_end_ms": 5190,
  "wifi_ms": 1450,
  "mqtt_ms": 2210,
  "cycle_ms": 5230,
  "tags": {
    "aabbccddee01": { "rssi": -74, "adverts": 2, "first_ms": 1210 }
  },
  "adverts_before_wifi": 1,
  "adverts_after_wifi": 1,
  "other_adverts_before_wifi": 35,
  "other_adverts_after_wifi": 61
}
```

| Field                                                   | Description                                                                                                                                                                                       |
| ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `firmware`                                              | Package version and git commit, with `-dirty` for local changes                                                                                                                                   |
| `client_id`                                             | `MQTT_CLIENT_ID`, the `publisher` in the readings                                                                                                                                                 |
| `chip`                                                  | ESP-IDF target                                                                                                                                                                                    |
| `cycle`                                                 | Cycles since a cold boot, a crash or a change of image, this one included. A gap means cycles without diagnostics                                                                                 |
| `cycles_failed`                                         | Of those, the ones that failed                                                                                                                                                                    |
| `uptime_s`                                              | Seconds since boot                                                                                                                                                                                |
| `settings`                                              | The settings that A/B tests compare: `BLE_SCAN_MODE`, `BLE_SCAN_DURATION` and `ANTENNA` (left out when unset)                                                                                     |
| `wifi_rssi`, `wifi_channel`, `wifi_bssid`               | The access point's signal (dBm), channel and BSSID, which roaming changes                                                                                                                         |
| `wifi_cache`                                            | `hit`: connected with the cached channel and BSSID. `miss`: nothing cached. `stale`: the cached values failed, so the board scanned. In the continuous mode, from the first connection after boot |
| `free_heap`, `min_free_heap`, `largest_free_block`      | Free heap now, its lowest since boot, and its largest free block, in bytes                                                                                                                        |
| `battery`                                               | With `BATTERY`: `mv`, and `level` (%), `rate` (%/h, positive while charging) and `usb` if the gauge has them. `null` when the read failed                                                         |
| `scan_start_ms`, `scan_end_ms`                          | When the BLE scan started and finished                                                                                                                                                            |
| `wifi_ms`, `mqtt_ms`                                    | When Wi-Fi and the broker connection were up. In the continuous mode, `0` if they were up all along                                                                                               |
| `cycle_ms`                                              | When the message was built                                                                                                                                                                        |
| `tags`                                                  | Per tag, by its MAC: the strongest RSSI (dBm), the advertisements received, and when the first one arrived                                                                                        |
| `adverts_before_wifi`, `adverts_after_wifi`             | The tags' advertisements before and after Wi-Fi connected. In the continuous mode, while Wi-Fi was down and up                                                                                    |
| `other_adverts_before_wifi`, `other_adverts_after_wifi` | Other BLE advertisements, counted the same way. They show how much the scan heard                                                                                                                 |
| `error`                                                 | Only when the BLE scan failed                                                                                                                                                                     |

All times are in milliseconds from the start of the cycle. The test bed's
[checker](../checker/README.md) turns the counts into rates over many cycles.

## Security

`WIFI_PASS` and `MQTT_PASSWORD` are plaintext in the `config` partition and in
`target/<chip>/config.bin`, which `make` writes to the partition. Physical
access to a board is enough to read them back with `espflash`/`esptool`.

ESP-IDF [flash encryption][flash-enc] prevents this. Enable it with
`CONFIG_SECURE_FLASH_ENC_ENABLED` in `sdkconfig.defaults`. It is off because the
first boot with it burns eFuses irreversibly and changes how the board is
flashed. Read the Espressif documentation before enabling it.

Anyone with the signing key and publish access to a board's
`<base_topic>/firmware/` topics can install firmware on the board, and that
firmware can read the Wi-Fi and MQTT passwords. Without the key, such a
publisher can still make the board install an older image signed with the same
key, so restrict those topics with the broker's ACLs.

The status page has no login. It only reads, and shows nothing secret, but
anyone on the network can open it. The board takes an IPv6 address from the
router too, so keep the firewall blocking incoming connections, as it does by
default.

[flash-enc]:
  https://docs.espressif.com/projects/esp-idf/en/stable/esp32/security/flash-encryption.html
