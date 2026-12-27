# --- Board configuration ---------------------------------------------------
# Set BOARD explicitly, as in `make flash BOARD=kitchen`, or let Make
# auto-detect the only attached board from its MAC address via
# boards/boards.conf. Set BOARD to empty to skip auto-detection, as in
# `make flash BOARD=`. boards.sh finds the boards and their ports.
#
# Auto-detection runs only for targets that need it and only when
# boards/boards.conf exists. ESPFLASH_PORT limits it to one port.
BOARD_TARGETS := all lint build image flash config ota publish-release monitor log
# The targets that talk to the board. They get its port in ESPFLASH_PORT.
PORT_TARGETS := flash config monitor log
BOARDS_SH = ESPFLASH_PORT='$(ESPFLASH_PORT)' WAIT='$(WAIT)' ./boards.sh

# Seconds to wait for a board's port. In deep sleep, the chip's own USB
# port is off.
WAIT ?= 75

ESPFLASH_MISSING = $(if $(shell command -v espflash 2>/dev/null),,$(error espflash not found. Run 'make setup' first))

# DEVICE and devices/ are the old names of BOARD and boards/.
ifneq ($(origin DEVICE),undefined)
  $(error DEVICE is now BOARD: use BOARD=$(DEVICE))
endif
ifneq ($(wildcard devices/devices.conf devices/*.mk),)
  $(error devices/ is now boards/. Move the files: mv devices/*.mk boards/; mv devices/devices.conf boards/boards.conf)
endif

# An update over MQTT needs no attached board, so it never auto-detects one.
ifneq ($(filter ota,$(MAKECMDGOALS)),)
  ifeq ($(BOARD),)
    $(error BOARD is required: the board to update, as in make ota BOARD=kitchen)
  endif
endif
ifneq ($(filter publish-release,$(MAKECMDGOALS)),)
  ifeq ($(BOARD),)
    $(error BOARD is required: the board whose broker gets the release, as in make publish-release BOARD=kitchen)
  endif
endif

ifneq ($(filter $(BOARD_TARGETS),$(MAKECMDGOALS)),)
  # Auto-detect the board when BOARD is not set at all
  ifeq ($(origin BOARD),undefined)
    ifneq ($(wildcard boards/boards.conf),)
      $(ESPFLASH_MISSING)
      $(info Auto-detecting the attached board...)
      DETECTED := $(shell $(BOARDS_SH) detect)
      ifeq ($(DETECTED),)
        $(error Auto-detection failed, see above)
      endif
      BOARD := $(word 1,$(DETECTED))
      ESPFLASH_PORT := $(word 2,$(DETECTED))
    endif
  endif

  ifneq ($(BOARD),)
    $(info Using board: $(BOARD))
    ifeq ($(wildcard boards/$(BOARD).mk),)
      $(error Board config 'boards/$(BOARD).mk' not found. Register with 'make register BOARD=$(BOARD)' first.)
    endif
    include boards/$(BOARD).mk
  endif

  ifneq ($(filter $(PORT_TARGETS),$(MAKECMDGOALS)),)
    $(ESPFLASH_MISSING)
    ifeq ($(ESPFLASH_PORT),)
      # A registered BOARD never falls back to another board.
      ifneq ($(and $(BOARD),$(wildcard boards/boards.conf)),)
        ESPFLASH_PORT := $(shell $(BOARDS_SH) port $(BOARD))
      else
        ESPFLASH_PORT := $(shell $(BOARDS_SH) only-port)
      endif
      ifeq ($(ESPFLASH_PORT),)
        $(error No port for the board, see above)
      endif
    endif
    $(info Using port: $(ESPFLASH_PORT))
  endif
endif
ifneq ($(ESPFLASH_PORT),)
  export ESPFLASH_PORT
endif

# Target chip. Override with CHIP=esp32 or in a board's .mk file.
CHIP ?= esp32c6

# --- Derive target triple and toolchain from CHIP ---
CHIPS := esp32 esp32c3 esp32c5 esp32c6 esp32s3
ifeq ($(CHIP),esp32)
  TARGET := xtensa-esp32-espidf
  TOOLCHAIN := +esp
else ifeq ($(CHIP),esp32c3)
  TARGET := riscv32imc-esp-espidf
  TOOLCHAIN :=
else ifeq ($(CHIP),esp32c5)
  TARGET := riscv32imac-esp-espidf
  TOOLCHAIN :=
else ifeq ($(CHIP),esp32c6)
  TARGET := riscv32imac-esp-espidf
  TOOLCHAIN :=
else ifeq ($(CHIP),esp32s3)
  TARGET := xtensa-esp32s3-espidf
  TOOLCHAIN := +esp
else
  $(error Unsupported CHIP=$(CHIP). Use one of: $(CHIPS))
endif
ifneq ($(and $(filter ota,$(MAKECMDGOALS)),$(filter esp32,$(CHIP))),)
  $(error The original ESP32 takes no OTA updates, see README.md)
endif

export MCU := $(CHIP)
# A target directory per chip: the C6 and C5 share a Rust target, but
# ESP-IDF's build can't switch chips in place. A directory set in the
# environment wins, such as the test bed's. esp-idf-sys looks for the crate
# (sdkconfig.defaults) next to the target directory unless
# CARGO_WORKSPACE_DIR says where it is.
export CARGO_TARGET_DIR ?= target/$(CHIP)
export CARGO_WORKSPACE_DIR ?= $(CURDIR)
CARGO := cargo $(TOOLCHAIN)

# The lib holds the pure-Rust modules. ESP-IDF is an espidf-only dependency,
# so the lib builds and tests on the host.
HOST_CARGO := cargo +$(shell awk -F'"' '/^channel/ { print $$2 }' ../rust-toolchain.toml)
HOST_TARGET := --target host-tuple

Q = $(if $(filter 1,$(V)),,@)

.DEFAULT_GOAL := help

.PHONY: help
help: ## Show this help
	@grep -hE '^[a-zA-Z-][a-zA-Z0-9_\.-]+:.*?## .*$$' $(MAKEFILE_LIST) | sort | awk 'BEGIN {FS = ":.*?## "}; {printf "\033[36m%-20s\033[0m %s\n", $$1, $$2}'
	@echo ''
	@echo 'Run `make setup` to install the toolchain, and again after pulling.'
	@echo ''
	@echo 'Override target chip: make <target> CHIP=esp32  (default: esp32c6)'
	@echo ''
	@echo 'Board config:  auto-detected from the attached board (see boards/),'
	@echo '               or choose:   make <target> BOARD=kitchen'
	@echo '               or skip:     make <target> BOARD='
	@echo 'Serial port:   found from BOARD, or set ESPFLASH_PORT=<port>'
	@echo '               (`make boards` lists the attached boards)'
	@echo ''
	@echo 'Print the commands that make runs: make <target> V=1'

.PHONY: .complete
.complete:
	@printf '%s\n' BOARD= CHIP= ESPFLASH_BAUD= ESPFLASH_PORT= REF= SECS= \
	  SIGNING_KEY= SIGNING_KEY_CMD= V= WAIT= \
	  $(addprefix BOARD=,$(basename $(notdir $(wildcard boards/*.mk)))) \
	  $(addprefix CHIP=,$(CHIPS)) \
	  $(addprefix ESPFLASH_PORT=,$(wildcard /dev/cu.usb* /dev/cu.wchusb* /dev/ttyACM* /dev/ttyUSB*)) \
	  REF=HEAD V=1
	@git for-each-ref --format='REF=%(refname:short)' refs/heads refs/tags 2>/dev/null || true

# --- Toolchain setup -------------------------------------------------------
# Tool versions are bumped by Renovate. Re-run `make setup` after pulling.
# renovate: datasource=crate depName=espflash
ESPFLASH_VERSION := 4.7.0
# renovate: datasource=crate depName=espup
ESPUP_VERSION := 0.19.0
# renovate: datasource=crate depName=ldproxy
LDPROXY_VERSION := 0.3.5
# The Xtensa Rust toolchain (`+esp`). CI builds ESP32-S3 with it too.
# renovate: datasource=github-releases depName=esp-rs/rust-build
XTENSA_TOOLCHAIN_VERSION := 1.100.0.0

.PHONY: setup
setup: ## Install the pinned tools and Xtensa toolchain
	cargo install --locked espflash@$(ESPFLASH_VERSION) espup@$(ESPUP_VERSION) ldproxy@$(LDPROXY_VERSION)
	espup install --toolchain-version $(XTENSA_TOOLCHAIN_VERSION) --skip-version-parse

.PHONY: all
all: lint test build ## Lint, test, and build

# esp-idf-sys doesn't rebuild ESP-IDF when its config in Cargo.toml changes,
# so a new component would be missing. After a new ESP_IDF_VERSION, the
# bootloader's CMake cache still points at the old ESP-IDF, and the build
# fails. esp-idf-sys also misses a new sdkconfig.defaults file.
ESP_IDF_SYS_STAMP = $(CARGO_TARGET_DIR)/$(TARGET)/esp-idf-sys.toml

.PHONY: esp-idf-sys-config
esp-idf-sys-config:
	@mkdir -p $(dir $(ESP_IDF_SYS_STAMP))
	@{ awk '/^\[/ { s = /^\[+package\.metadata\.esp-idf-sys/ } s && !/^[ \t]*(#|$$)/' Cargo.toml; \
	  grep -E '^ESP_IDF_VERSION *=' .cargo/config.toml; ls sdkconfig.defaults*; } >$(ESP_IDF_SYS_STAMP).new
	@if ! cmp -s $(ESP_IDF_SYS_STAMP).new $(ESP_IDF_SYS_STAMP); then \
	  echo "New esp-idf-sys config: cleaning its build"; \
	  $(CARGO) clean -p esp-idf-sys --target $(TARGET) && \
	  $(CARGO) clean -p esp-idf-sys --target $(TARGET) --release; \
	fi
	@mv $(ESP_IDF_SYS_STAMP).new $(ESP_IDF_SYS_STAMP)

.PHONY: lint
lint: esp-idf-sys-config ## Format and lint
	$(CARGO) fmt
	$(CARGO) clippy --target $(TARGET) -- -D clippy::all -W clippy::pedantic
	$(HOST_CARGO) clippy $(HOST_TARGET) --lib --tests --bin ruuvi2mqtt-config -- -D clippy::all -W clippy::pedantic

.PHONY: test
test: ## Run host-side unit tests (pure-Rust modules only)
	$(HOST_CARGO) test $(HOST_TARGET) --lib

.PHONY: build
build: esp-idf-sys-config ## Build the firmware (release)
	@echo 'Building the firmware for $(CHIP)...'
	$(Q)$(CARGO) build --release --target $(TARGET) --bin ruuvi2mqtt-esp32

CONFIG_FILE = $(CARGO_TARGET_DIR)/config.bin
REF_DIR = $(CARGO_TARGET_DIR)/ref
# A release outlives its CI run's artifact.
REF_FIRMWARE = $(if $(shell printf '%s\n' '$(REF)' | grep -Ex 'v[0-9]+\.[0-9]+\.[0-9]+'),./release-firmware.sh,./run-artifact.sh)
# $(call layout,<jq path>): a value from REF's flash.json. REF's layout can
# differ from the checkout's.
layout = $(or $(shell jq -er '$(1)' $(REF_DIR)/flash.json 2>/dev/null),$(error No $(1) in $(REF_DIR)/flash.json))
csv_column = $(if $(filter offset,$(1)),4,5)
# $(call partition,<name>,offset|size)
partition = $(if $(REF),$(call layout,.partitions.$(1).$(2)),$(shell awk -F, '$$1 == "$(1)" { gsub(/ /, "", $$$(call csv_column,$(2))); print $$$(call csv_column,$(2)) }' partitions.csv))
CONFIG_OFFSET = $(call partition,config,offset)

# --- Signed images -----------------------------------------------------------
# The newest ESP-IDF build: its bootloader, its sdkconfig.h, and the Python
# environment that has espsecure and esptool. Cargo's build directory has
# esp-idf-sys-<hash>/ in its older layout and esp-idf-sys/<hash>/ in its newer
# one.
IDF_BUILD = $(patsubst %/bootloader/bootloader.bin,%,$(shell ls -t \
  $(CARGO_TARGET_DIR)/$(TARGET)/release/build/esp-idf-sys-*/out/build/bootloader/bootloader.bin \
  $(CARGO_TARGET_DIR)/$(TARGET)/release/build/esp-idf-sys/*/out/build/bootloader/bootloader.bin \
  2>/dev/null | head -1))
IDF_PYTHON = $(dir $(shell sed -n 's/^PYTHON:[A-Z]*=//p' $(IDF_BUILD)/CMakeCache.txt 2>/dev/null))
IDF_PYTHON_MISSING = $(if $(IDF_PYTHON),,$(error No ESP-IDF build with a Python environment in $(CARGO_TARGET_DIR)/$(TARGET)/release/build))
# $(call tool_missing,<tool>): fails unless the ESP-IDF build or the PATH has
# the tool: `REF=` needs no build.
tool_missing = $(if $(shell command -v $(IDF_PYTHON)$(1) 2>/dev/null),,$(error $(1) not found: build the firmware once, which installs it with ESP-IDF, or install esptool))
ESPSECURE = $(IDF_PYTHON)espsecure
ESPTOOL = $(IDF_PYTHON)esptool $(if $(ESPFLASH_PORT),--port $(ESPFLASH_PORT)) $(if $(ESPFLASH_BAUD),--baud $(ESPFLASH_BAUD))
ELF = $(CARGO_TARGET_DIR)/$(TARGET)/release/ruuvi2mqtt-esp32
IMAGE = $(CARGO_TARGET_DIR)/firmware.bin
BOOTLOADER = $(if $(REF),$(REF_DIR)/bootloader.bin,$(IDF_BUILD)/bootloader/bootloader.bin)
SDKCONFIG_H = $(IDF_BUILD)/config/sdkconfig.h
# $(call sdkconfig,<name>): the value of an option in the build's sdkconfig.h.
sdkconfig = $(or $(shell sed -n 's/^\#define $(1) //p' $(SDKCONFIG_H)),$(error No $(1) in $(SDKCONFIG_H)))
BOOTLOADER_OFFSET = $(if $(REF),$(call layout,.bootloader.offset),$(call sdkconfig,CONFIG_BOOTLOADER_OFFSET_IN_FLASH))
PARTITION_TABLE = $(if $(REF),$(REF_DIR)/partitions.bin,$(CARGO_TARGET_DIR)/partitions.bin)
PARTITION_TABLE_OFFSET = $(if $(REF),$(call layout,.partition_table.offset),$(call sdkconfig,CONFIG_PARTITION_TABLE_OFFSET))
OTADATA_BLANK = $(CARGO_TARGET_DIR)/otadata.bin
OTA_DIR = $(CARGO_TARGET_DIR)/ota

# Signs $(IMAGE).unsigned into $(IMAGE). The key that SIGNING_KEY_CMD prints
# stays in a shell variable, not in a file.
ifneq ($(SIGNING_KEY_CMD),)
SIGN = key=$$($(SIGNING_KEY_CMD)) && [ -n "$$key" ] || \
	  { echo 'SIGNING_KEY_CMD printed no key' >&2; exit 1; }; \
	printf '%s\n' "$$key" | $(ESPSECURE) sign-data --version 2 --keyfile /dev/stdin --output $(IMAGE) $(IMAGE).unsigned
else
SIGN = $(ESPSECURE) sign-data --version 2 --keyfile '$(SIGNING_KEY)' --output $(IMAGE) $(IMAGE).unsigned
endif

# Fails before the build when the key settings can't sign.
.PHONY: signing-key
signing-key:
ifneq ($(CHIP),esp32)
ifeq ($(SIGNING_KEY)$(SIGNING_KEY_CMD),)
	$(error SIGNING_KEY or SIGNING_KEY_CMD is required: the path of the RSA-3072 key that signs the image, or a command that prints the key, see README.md)
endif
ifneq ($(and $(SIGNING_KEY),$(SIGNING_KEY_CMD)),)
	$(error Set only one of SIGNING_KEY and SIGNING_KEY_CMD. A board's .mk file can clear the other one, as in SIGNING_KEY_CMD =)
endif
endif

# For script/release.
.PHONY: print-espsecure
print-espsecure:
	@echo '$(ESPSECURE)'

.PHONY: image
image: signing-key build ## Build and sign the firmware image, with SIGNING_KEY or SIGNING_KEY_CMD
ifeq ($(CHIP),esp32)
	@# No signed apps on the original ESP32.
	@echo 'Making the image...'
	$(Q)espflash save-image --chip $(CHIP) $(ELF) $(IMAGE)
else
	$(IDF_PYTHON_MISSING)
	@echo 'Making the image...'
	$(Q)espflash save-image --chip $(CHIP) $(ELF) $(IMAGE).unsigned
	@echo 'Signing the image...'
	$(Q)$(SIGN)
endif

.PHONY: artifact-image
artifact-image: signing-key
	$(call tool_missing,espsecure)
	@mkdir -p $(CARGO_TARGET_DIR)
	$(Q)ESPSECURE='$(ESPSECURE)' $(REF_FIRMWARE) $(CHIP) '$(REF)' $(REF_DIR)
	@cp $(REF_DIR)/firmware-unsigned.bin $(IMAGE).unsigned
	@echo 'Signing the image...'
	$(Q)$(SIGN)

# Fails on an invalid configuration before anything is flashed.
.PHONY: config-file
config-file:
	@mkdir -p $(CARGO_TARGET_DIR)
	$(Q)$(HOST_CARGO) run --quiet $(HOST_TARGET) --bin ruuvi2mqtt-config -- $(CHIP) $(CONFIG_FILE)

.PHONY: flash
flash: $(if $(REF),artifact-image,image) config-file ## Build, sign and flash the firmware and the configuration, or REF's firmware (`make flash monitor` to watch it)
	$(if $(REF),,$(Q)espflash partition-table --to-binary -o $(PARTITION_TABLE) partitions.csv)
	@head -c $$(($(call partition,otadata,size))) /dev/zero | LC_ALL=C tr '\0' '\377' >$(OTADATA_BLANK)
	$(if $(REF),$(call tool_missing,esptool),$(IDF_PYTHON_MISSING))
	@# ESP-IDF's bootloader, for the rollback. A blank otadata boots ota_0.
	@# Its header has `CONFIG_ESPTOOLPY_FLASHSIZE`, 2 MB by default, too small
	@# for the partitions, so `--flash-size detect` writes the board's size.
	@echo 'Flashing the board...'
	$(Q)$(ESPTOOL) --chip $(CHIP) write-flash --flash-size detect \
	  $(BOOTLOADER_OFFSET) $(BOOTLOADER) \
	  $(PARTITION_TABLE_OFFSET) $(PARTITION_TABLE) \
	  $(call partition,otadata,offset) $(OTADATA_BLANK) \
	  $(CONFIG_OFFSET) $(CONFIG_FILE) \
	  $(call partition,ota_0,offset) $(IMAGE)

.PHONY: config
config: config-file ## Write only the configuration, without building the firmware
	@echo 'Writing the configuration...'
	$(Q)espflash write-bin --non-interactive $(CONFIG_OFFSET) $(CONFIG_FILE)

.PHONY: ota
ota: $(if $(REF),artifact-image,image) ## Build, sign and install the firmware over MQTT on BOARD, or REF's firmware
	@mkdir -p $(OTA_DIR)
	@# Not CONFIG_FILE, which holds what `make flash` or `make config` last wrote.
	$(Q)$(HOST_CARGO) run --quiet $(HOST_TARGET) --bin ruuvi2mqtt-config -- $(CHIP) $(OTA_DIR)/config.bin --ota $(OTA_DIR)
	@trap 'rm -f $(OTA_DIR)/mosquitto_pub' EXIT; set -e; \
	{ read -r image; read -r install; read -r command; } <$(OTA_DIR)/install; \
	echo "Publishing $(IMAGE) to $$image"; \
	XDG_CONFIG_HOME=$(OTA_DIR) mosquitto_pub -q 1 -r -t "$$image" -f $(IMAGE); \
	XDG_CONFIG_HOME=$(OTA_DIR) mosquitto_pub -q 1 -r -t "$$install" -m "$$command"; \
	echo "Published the install command to $$install"

RELEASE_URL = https://github.com/tmatilai/ruuvi2mqtt/releases/$(if $(RELEASE),download/$(RELEASE),latest/download)
RELEASE_DIR = $(CARGO_TARGET_DIR)/release
# Equals `MAX_MANIFEST_SIZE` in the app's `src/firmware.rs`. An instance with
# `firmware.publish_releases` can't receive a larger retained manifest.
MAX_MANIFEST_SIZE = 65536

.PHONY: publish-release
publish-release: ## Publish a release to BOARD's broker, retained: the latest, or RELEASE=v<version>
	@mkdir -p $(OTA_DIR) $(RELEASE_DIR)
	$(Q)$(HOST_CARGO) run --quiet $(HOST_TARGET) --bin ruuvi2mqtt-config -- $(CHIP) $(OTA_DIR)/config.bin --ota $(OTA_DIR)
	@trap 'rm -f $(OTA_DIR)/mosquitto_pub' EXIT; set -e; \
	{ read -r image; read -r install; read -r command; read -r base; } <$(OTA_DIR)/install; \
	manifest=$(RELEASE_DIR)/esp32-manifest.json; \
	curl -fsSL --max-filesize $(MAX_MANIFEST_SIZE) -o "$$manifest" "$(RELEASE_URL)/esp32-manifest.json"; \
	jq -r '.chips | to_entries[] | "\(.key) \(.value.image.name) \(.value.image.sha256)"' "$$manifest" >$(RELEASE_DIR)/images; \
	while read -r chip name sha256; do \
	  case "$$chip$$name" in */*) echo "Invalid chip or file name in the manifest: $$chip $$name" >&2; exit 1;; esac; \
	  curl -fsSL -o "$(RELEASE_DIR)/$$name" "$(RELEASE_URL)/$$name"; \
	  actual=$$( (sha256sum "$(RELEASE_DIR)/$$name" 2>/dev/null || shasum -a 256 "$(RELEASE_DIR)/$$name") | cut -d' ' -f1); \
	  [ "$$actual" = "$$sha256" ] || { echo "$$name has the SHA-256 $$actual, but the manifest says $$sha256" >&2; exit 1; }; \
	done <$(RELEASE_DIR)/images; \
	while read -r chip name sha256; do \
	  echo "Publishing $$name to $$base/firmware/$$chip"; \
	  XDG_CONFIG_HOME=$(OTA_DIR) mosquitto_pub -q 1 -r -t "$$base/firmware/$$chip" -f "$(RELEASE_DIR)/$$name"; \
	done <$(RELEASE_DIR)/images; \
	XDG_CONFIG_HOME=$(OTA_DIR) mosquitto_pub -q 1 -r -t "$$base/firmware/manifest" -f "$$manifest"; \
	echo "Published firmware $$(jq -r .version "$$manifest") to $$base/firmware/manifest"

.PHONY: monitor
monitor: ## Open the interactive serial monitor
	espflash monitor

# Seconds of serial output for `make log`, a bit over one cycle by default
SECS ?= 70

.PHONY: log
log: ## Print the serial output for SECS seconds, without prompts
	$(BOARDS_SH) log $(SECS)

.PHONY: boards
boards: ## List the attached boards (resets unknown ones behind a USB-UART bridge)
	@$(BOARDS_SH) list

.PHONY: register
register: ## Register the attached board as BOARD (make register BOARD=kitchen)
ifndef BOARD
	$(error BOARD is required. Usage: make register BOARD=kitchen)
endif
	@$(BOARDS_SH) register $(BOARD)

.PHONY: clean
clean: ## Remove build artifacts
	$(CARGO) clean
