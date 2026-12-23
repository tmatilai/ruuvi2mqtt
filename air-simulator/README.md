# Ruuvi Air simulator

ESP32 firmware that advertises like a Ruuvi Air and a RuuviTag, for testing
ruuvi2mqtt without them. It runs the Air's three advertising sets from one
static random address, and the RuuviTag's set from another:

| Set      | Format | Advertising | PHY                      | Interval    |
| -------- | ------ | ----------- | ------------------------ | ----------- |
| legacy   | 6      | legacy      | 1M                       | 211–319 ms  |
| extended | E1     | extended    | 1M primary, 2M secondary | 211–319 ms  |
| coded    | E1     | extended    | Coded                    | 800–1000 ms |
| ruuvitag | 5      | legacy      | 1M                       | 1285 ms     |

The Air's advertising data matches its firmware's `src/ble_adv.c` at
[ruuvi/ruuvi.air.main](https://github.com/ruuvi/ruuvi.air.main) commit 69a3ffb,
except that no set is connectable. The simulator transmits at +20 dBm, the
chips' maximum, so that scanners hear it through walls.

## Values

The simulator sends a new reading every second. The values come from the cases
in `src/cases.rs`, which the measurement sequence number selects in turn.

The checker compares the published readings with the same cases, see
`--simulated` in [its README](../checker/README.md). After a change to the
cases, rebuild the checker and flash the simulator: the check fails if their
cases differ.

## Usage

Needs the toolchain of `../ruuvi2mqtt-esp32`
(`make -C ../ruuvi2mqtt-esp32 setup`) and a Bluetooth 5 chip: ESP32-C3, C5, C6
or S3.

```sh
make flash log CHIP=esp32c5
```

The board is found as in the firmware: the only attached board is looked up in
the firmware's `boards/boards.conf`, or `BOARD=<name>` chooses one, and its
`boards/<name>.mk` sets `CHIP` and the LED. `BOARD=` skips the registry, and
`ESPFLASH_PORT=<port>` chooses the port. `make boards` lists the boards. The
boot log shows the addresses in lines like
`Advertising as C0:FF:EE:00:A1:12 (Ruuvi A112): air`. Add them to the ruuvi2mqtt
config, the Air's with `model: air`.

Compile-time environment variables:

- `AIR_MAC`: the Air's address. It must be static random, so the first byte is
  C0–FF. Default: the chip's Bluetooth MAC with the two top bits set. The
  RuuviTag's address is the same, with the last byte one higher.
- `AIR_SETS`: a comma-separated list of the sets to run. Default:
  `legacy,extended,coded,ruuvitag`. A chip without the Coded PHY logs a warning
  and runs the others.
- `ANTENNA`: as in the firmware. A XIAO ESP32-C6 needs it.
- `LED_MODE`, `LED_TYPE`, `LED_GPIO`, `LED_ACTIVE_LOW` and `LED_COLOR`: as in
  the firmware. With `LED_MODE=on`, the default when `LED_GPIO` is set, the LED
  breathes slowly and dimly every 6 s, to show that the simulator runs. `errors`
  keeps it dark, as nothing fails. A plain LED (`gpio`) peaks at an eighth of
  full brightness.

`make test` runs the encoder's tests on the host. They check it against the test
vectors of the specs and of Ruuvi's encoder, and ruuvi-sensor-protocol's
decoder.
