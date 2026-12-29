SHELL := /bin/bash
.SHELLFLAGS := -eu -o pipefail -c

ROOT := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))
ANDROID_DIR := $(ROOT)/android
APP_ID := io.github.mrfastwind.meshaudio
BUILD_TYPE ?= debug
PREFIX ?= $(HOME)/.local
DESTDIR ?=

TOOLCHAIN_ROOT ?= $(abspath $(ROOT)/../../toolchains)
ANDROID_HOME ?= $(if $(wildcard $(TOOLCHAIN_ROOT)/sdk),$(TOOLCHAIN_ROOT)/sdk,$(HOME)/Android/Sdk)
ANDROID_SDK_ROOT ?= $(ANDROID_HOME)
JAVA_HOME ?= $(firstword $(wildcard $(TOOLCHAIN_ROOT)/jdk-* /usr/lib/jvm/java-21-openjdk* /usr/lib/jvm/java-17-openjdk*))
ANDROID_NDK_HOME ?= $(lastword $(sort $(wildcard $(ANDROID_HOME)/ndk/*)))
ANDROID_API_LEVEL ?= 26
NDK_BIN := $(ANDROID_NDK_HOME)/toolchains/llvm/prebuilt/linux-x86_64/bin
ADB ?= $(if $(wildcard $(ANDROID_HOME)/platform-tools/adb),$(ANDROID_HOME)/platform-tools/adb,adb)
CARGO ?= cargo
GRADLE := $(ANDROID_DIR)/gradlew
GRADLE_TASK := $(if $(filter release,$(BUILD_TYPE)),assembleRelease,assembleDebug)
APK := $(ANDROID_DIR)/app/build/outputs/apk/$(BUILD_TYPE)/app-$(BUILD_TYPE).apk
ANDROID_ABIS ?= arm64-v8a x86_64
UI_SRC := $(ROOT)/crates/linux-ui/mesh_audio_ui.c
UI_HTML := $(ROOT)/crates/linux-ui/ui.html
UI_HTML_H := $(ROOT)/target/ui_html.h
UI_EMBED := $(ROOT)/scripts/embed-ui.py
UI_BIN := $(ROOT)/target/release/mesh-audio-ui
UI_CFLAGS := $(shell pkg-config --cflags webkitgtk-6.0 2>/dev/null)
UI_LIBS := $(shell pkg-config --libs webkitgtk-6.0 2>/dev/null)
PACKAGING_DIR := $(ROOT)/packaging/linux
APP_DIR ?= $(PREFIX)/share/applications
SYSTEMD_USER_DIR ?= $(HOME)/.config/systemd/user
CONFIG_DIR ?= $(HOME)/.config/mesh-audio
STATE_DIR ?= $(HOME)/.local/state/mesh-audio
LEGACY_CONFIG_DIR ?= $(HOME)/.config/edge-bt
LEGACY_STATE_DIR ?= $(HOME)/.local/state/edge-bt
ICON_DIR ?= $(PREFIX)/share/icons/hicolor
ICON_SVG := $(ROOT)/assets/branding/meshaudio-icon.svg
ICON_PNG := $(ROOT)/assets/branding/meshaudio-icon.png
APP_DESKTOP := $(APP_ID).desktop
DOC_DIR ?= $(PREFIX)/share/doc/mesh-audio
ENABLE_SERVICE ?= 1
SYSTEMCTL_USER_OK := $(shell command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1 && echo 1 || echo 0)

LINUX_PACKAGE ?= $(ROOT)/dist/MeshAudio-linux-x86_64.tar.gz
LINUX_STAGE ?= $(ROOT)/dist/MeshAudio-linux-x86_64
WINDOWS_TARGET ?= x86_64-pc-windows-msvc
WINDOWS_CROSS ?= 0
ifeq ($(WINDOWS_CROSS),1)
WINDOWS_CARGO := $(CARGO) xwin
else
WINDOWS_CARGO := $(CARGO)
endif
WINDOWS_OUT := $(ROOT)/target/$(WINDOWS_TARGET)/release
WINDOWS_STAGE ?= $(ROOT)/dist/MeshAudio-windows-x86_64
WINDOWS_ZIP ?= $(ROOT)/dist/MeshAudio-windows-x86_64.zip
export ANDROID_HOME ANDROID_SDK_ROOT JAVA_HOME
export PATH := $(if $(JAVA_HOME),$(JAVA_HOME)/bin:)$(PATH)

.PHONY: all build build-daemon build-ui build-linux build-android android-native package-linux \
	build-windows package-windows windows-check clean-windows \
	install install-linux install-gui install-daemon install-docs install-android \
	uninstall uninstall-linux uninstall-gui uninstall-daemon uninstall-android \
	start-daemon stop-daemon restart-daemon status-daemon logs-daemon \
	enable-daemon disable-daemon run-ui firewall-open firewall-close firewall-status \
	update test clean clean-linux clean-android check-android-tools help

all: build

help:
	@printf '%s\n' \
		'Targets:' \
		'  make build                 build Linux daemon + GTK UI + Android debug APK' \
		'  make build-linux           build Linux daemon and mesh-audio-ui' \
		'  make package-linux         build dist/MeshAudio-linux-x86_64.tar.gz' \
		'  make build-android         cross-build Rust core, JNI lib, and APK' \
		'  make build-windows         build Windows daemon + browser UI launcher' \
		'  make package-windows       build Windows zip package with PowerShell installer' \
		'  make windows-check         cargo check Windows target' \
		'  make install               install Linux (GUI+daemon+systemd) + adb APK' \
		'  make install-linux         install Linux GUI + daemon + systemd user unit' \
		'  make install-gui           install mesh-audio-ui + desktop launcher + icon' \
		'  make install-docs          install LICENSE, README, disclaimer' \
		'  make install-daemon        install daemon, env config, systemd unit; enable+start' \
		'  make install-android       adb install -r APK' \
		'  make start/stop/restart-daemon   control systemd --user mesh-audio.service' \
		'  make status-daemon         systemctl --user status mesh-audio.service' \
		'  make logs-daemon           journalctl --user -u mesh-audio.service -f' \
		'  make enable/disable-daemon enable/disable and start/stop service' \
		'  make firewall-open         UFW allow MeshAudio 47100/udp + 47101/tcp (needs sudo)' \
		'  make firewall-close        UFW remove MeshAudio firewall rules (needs sudo)' \
		'  make firewall-status       show UFW status' \
		'  make uninstall             remove Linux install + systemd unit + APK' \
		'  make update                rebuild and reinstall all targets' \
		'  make test                  fmt + clippy + cargo tests + C ABI smoke' \
		'  make clean                 remove builds and generated JNI libs' \
		'' \
		'Options: BUILD_TYPE=debug|release PREFIX=~/.local ENABLE_SERVICE=1|0' \
		'  ANDROID_ABIS="arm64-v8a x86_64" SYSTEMD_USER_DIR=... CONFIG_DIR=... STATE_DIR=...' \
		'Overrides: ANDROID_HOME ANDROID_NDK_HOME JAVA_HOME CARGO ADB' \
		''

build: build-linux build-android

build-linux: build-daemon build-ui

package-linux: build-linux
	python3 "$(ROOT)/scripts/package-linux.py" "$(ROOT)" "$(LINUX_STAGE)" "$(LINUX_PACKAGE)"
	@echo "Packaged $(LINUX_PACKAGE)"

build-daemon:
	$(CARGO) build --release -p mesh-audio-linux

build-ui: $(UI_BIN)

$(UI_HTML_H): $(UI_HTML) $(UI_EMBED)
	@mkdir -p "$(dir $@)"
	python3 "$(UI_EMBED)" "$(UI_HTML)" "$(UI_HTML_H)"

$(UI_BIN): $(UI_SRC) $(UI_HTML_H)
	@mkdir -p "$(dir $@)"
	@pkg-config --exists webkitgtk-6.0 || { echo "error: WebKitGTK 6 dev package not found (pkg-config webkitgtk-6.0)"; exit 1; }
	gcc -std=c11 -O2 -Wall -Wextra -Werror -I"$(dir $(UI_HTML_H))" $(UI_CFLAGS) "$(UI_SRC)" $(UI_LIBS) -o "$@"

check-android-tools:
	@if [ -z "$(JAVA_HOME)" ] || [ ! -x "$(JAVA_HOME)/bin/java" ]; then \
		echo "error: JAVA_HOME not found (set JAVA_HOME to JDK 17/21)"; exit 1; fi
	@if [ ! -d "$(ANDROID_HOME)" ]; then \
		echo "error: ANDROID_HOME not found at $(ANDROID_HOME)"; exit 1; fi
	@if [ -z "$(ANDROID_NDK_HOME)" ] || [ ! -d "$(ANDROID_NDK_HOME)" ]; then \
		echo "error: Android NDK not found under $(ANDROID_HOME)/ndk"; exit 1; fi
	@if [ ! -x "$(NDK_BIN)/aarch64-linux-android$(ANDROID_API_LEVEL)-clang" ]; then \
		echo "error: NDK clang not found at $(NDK_BIN)"; exit 1; fi
	@command -v $(CARGO) >/dev/null || { echo "error: cargo not found"; exit 1; }
	@if ! $(CARGO) --version >/dev/null 2>&1; then echo "error: cargo is broken"; exit 1; fi
	@if ! rustup target list --installed 2>/dev/null | grep -q aarch64-linux-android; then \
		echo "error: missing Rust Android targets; run: rustup target add aarch64-linux-android x86_64-linux-android"; exit 1; fi

android-native: check-android-tools
	@mkdir -p "$(ANDROID_DIR)/app/src/main/assets"
	@cp "$(UI_HTML)" "$(ANDROID_DIR)/app/src/main/assets/ui.html"
	@set -e; \
	for abi in $(ANDROID_ABIS); do \
		case "$$abi" in \
			arm64-v8a) triple="aarch64-linux-android"; clang="aarch64-linux-android$(ANDROID_API_LEVEL)-clang"; envvar="CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER" ;; \
			x86_64) triple="x86_64-linux-android"; clang="x86_64-linux-android$(ANDROID_API_LEVEL)-clang"; envvar="CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER" ;; \
			*) echo "error: unsupported ABI $$abi"; exit 1 ;; \
		esac; \
		echo "==> Android $$abi ($$triple)"; \
		env $$envvar="$(NDK_BIN)/$$clang" $(CARGO) build -p mesh-audio-core --target "$$triple" --release; \
		mkdir -p "$(ANDROID_DIR)/app/src/main/jniLibs/$$abi"; \
		"$(NDK_BIN)/$$clang" -shared -fPIC -O2 -I "$(ROOT)/include" \
			"$(ANDROID_DIR)/app/src/main/cpp/mesh_audio_jni.c" \
			"$(ROOT)/target/$$triple/release/libmesh_audio_core.a" \
			-o "$(ANDROID_DIR)/app/src/main/jniLibs/$$abi/libmesh_audio_android.so" \
			-lm -ldl -llog; \
	done

build-android: android-native
	cd "$(ANDROID_DIR)" && ./gradlew $(GRADLE_TASK) --no-daemon

build-windows:
	$(WINDOWS_CARGO) build --release -p mesh-audio-windows --target $(WINDOWS_TARGET)

windows-check:
	$(CARGO) check -p mesh-audio-windows --target $(WINDOWS_TARGET)

package-windows: build-windows
	@rm -rf "$(WINDOWS_STAGE)" "$(WINDOWS_ZIP)"
	@mkdir -p "$(WINDOWS_STAGE)" "$(dir $(WINDOWS_ZIP))"
	cp "$(WINDOWS_OUT)/mesh-audio-windows.exe" "$(WINDOWS_OUT)/mesh-audio-ui.exe" "$(WINDOWS_STAGE)/"
	cp "$(ROOT)/assets/branding/meshaudio.ico" "$(ROOT)/LICENSE" "$(ROOT)/DISCLAIMER.md" "$(WINDOWS_STAGE)/"
	cp "$(PACKAGING_DIR)/../windows/install.ps1" "$(PACKAGING_DIR)/../windows/uninstall.ps1" "$(PACKAGING_DIR)/../windows/README-windows.txt" "$(WINDOWS_STAGE)/"
	python3 "$(ROOT)/scripts/package-windows.py" "$(WINDOWS_STAGE)" "$(WINDOWS_ZIP)"
	@echo "Packaged $(WINDOWS_ZIP)"

clean-windows:
	rm -rf "$(ROOT)/target/$(WINDOWS_TARGET)" "$(WINDOWS_STAGE)" "$(WINDOWS_ZIP)"


install: install-linux install-android

install-linux: install-gui install-daemon install-docs

install-gui: build-ui
	install -Dm755 "$(UI_BIN)" "$(DESTDIR)$(PREFIX)/bin/mesh-audio-ui"
	@mkdir -p "$(DESTDIR)$(APP_DIR)" "$(DESTDIR)$(ICON_DIR)/scalable/apps" "$(DESTDIR)$(ICON_DIR)/512x512/apps"
	sed -e 's|@BIN_DIR@|$(PREFIX)/bin|g' \
		-e 's|@APP_ID@|$(APP_ID)|g' \
		"$(PACKAGING_DIR)/io.github.mrfastwind.meshaudio.desktop.in" \
		> "$(DESTDIR)$(APP_DIR)/$(APP_DESKTOP)"
	chmod 644 "$(DESTDIR)$(APP_DIR)/$(APP_DESKTOP)"
	install -m644 "$(ICON_SVG)" "$(DESTDIR)$(ICON_DIR)/scalable/apps/$(APP_ID).svg"
	install -m644 "$(ICON_PNG)" "$(DESTDIR)$(ICON_DIR)/512x512/apps/$(APP_ID).png"
	@rm -f "$(DESTDIR)$(APP_DIR)/edge-bt-ui.desktop" "$(DESTDIR)$(PREFIX)/bin/edge-bt-ui"
	@echo "Installed GUI: $(DESTDIR)$(PREFIX)/bin/mesh-audio-ui, $(DESTDIR)$(APP_DIR)/$(APP_DESKTOP), icon $(APP_ID)"

install-daemon: build-daemon
	@mkdir -p "$(CONFIG_DIR)" "$(STATE_DIR)" "$(SYSTEMD_USER_DIR)"
	@if [ -d "$(LEGACY_STATE_DIR)" ]; then \
		for f in "$(LEGACY_STATE_DIR)"/paired-*.list; do \
			[ -e "$$f" ] || continue; \
			b=$$(basename "$$f"); \
			if [ ! -e "$(STATE_DIR)/$$b" ]; then cp -p "$$f" "$(STATE_DIR)/$$b"; echo "Migrated paired state $$b"; fi; \
		done; \
	fi
	@if [ -f "$(LEGACY_CONFIG_DIR)/edge-bt.env" ] && [ ! -f "$(CONFIG_DIR)/mesh-audio.env" ]; then \
		sed -e 's/EDGE_BT_ARGS/MESH_AUDIO_ARGS/g' -e 's|edge-bt|mesh-audio|g' \
			"$(LEGACY_CONFIG_DIR)/edge-bt.env" > "$(CONFIG_DIR)/mesh-audio.env"; \
		echo "Migrated legacy config to $(CONFIG_DIR)/mesh-audio.env"; \
	fi
	@if [ ! -f "$(CONFIG_DIR)/mesh-audio.env" ]; then \
		install -m644 "$(PACKAGING_DIR)/mesh-audio.env" "$(CONFIG_DIR)/mesh-audio.env"; \
		echo "Installed config template $(CONFIG_DIR)/mesh-audio.env"; \
	fi
	@if [ "$(SYSTEMCTL_USER_OK)" = "1" ]; then \
		systemctl --user disable --now edge-bt.service >/dev/null 2>&1 || true; \
	fi
	@rm -f "$(SYSTEMD_USER_DIR)/edge-bt.service" "$(PREFIX)/bin/edge-bt-linux"
	@rm -rf "$(LEGACY_CONFIG_DIR)" "$(LEGACY_STATE_DIR)"
	install -Dm755 "$(ROOT)/target/release/mesh-audio-linux" "$(DESTDIR)$(PREFIX)/bin/mesh-audio-linux"
	sed -e 's|@BIN_DIR@|$(PREFIX)/bin|g' \
		-e 's|@STATE_DIR@|$(STATE_DIR)|g' \
		-e 's|@ENV_FILE@|$(CONFIG_DIR)/mesh-audio.env|g' \
		"$(PACKAGING_DIR)/mesh-audio.service.in" \
		> "$(SYSTEMD_USER_DIR)/mesh-audio.service"
	chmod 644 "$(SYSTEMD_USER_DIR)/mesh-audio.service"
	@if [ "$(SYSTEMCTL_USER_OK)" = "1" ]; then \
		systemctl --user daemon-reload; \
		if [ "$(ENABLE_SERVICE)" = "1" ]; then \
			systemctl --user enable mesh-audio.service; \
			systemctl --user restart mesh-audio.service; \
			echo "Enabled and started systemd user service mesh-audio.service"; \
		else \
			echo "Installed systemd user unit (ENABLE_SERVICE=0; not started)"; \
		fi; \
	else \
		echo "Note: systemd --user unavailable; installed unit at $(SYSTEMD_USER_DIR)/mesh-audio.service"; \
	fi
	@if [ -f /etc/ufw/ufw.conf ] && grep -q '^ENABLED=yes' /etc/ufw/ufw.conf; then \
		echo "Note: UFW is enabled. Run 'make firewall-open' (sudo) to allow UDP 47100 + TCP 47101 from peers."; \
	fi

install-docs:
	install -Dm644 "$(ROOT)/LICENSE" "$(DESTDIR)$(DOC_DIR)/LICENSE"
	install -Dm644 "$(ROOT)/README.md" "$(DESTDIR)$(DOC_DIR)/README.md"
	install -Dm644 "$(ROOT)/DISCLAIMER.md" "$(DESTDIR)$(DOC_DIR)/DISCLAIMER.md"
	@echo "Installed docs: $(DESTDIR)$(DOC_DIR)"

start-daemon:
	systemctl --user start mesh-audio.service

stop-daemon:
	-systemctl --user stop mesh-audio.service

restart-daemon:
	systemctl --user restart mesh-audio.service

status-daemon:
	systemctl --user status mesh-audio.service --no-pager

logs-daemon:
	journalctl --user -u mesh-audio.service -f

enable-daemon:
	systemctl --user enable --now mesh-audio.service

disable-daemon:
	-systemctl --user disable --now mesh-audio.service

run-ui:
	"$(PREFIX)/bin/mesh-audio-ui"

firewall-status:
	-ufw status verbose

firewall-open:
	sudo ufw allow 47100/udp comment 'MeshAudio control'
	sudo ufw allow 47101/tcp comment 'MeshAudio audio'

firewall-close:
	-sudo ufw delete allow 47100/udp
	-sudo ufw delete allow 47101/tcp

install-android: build-android
	@command -v "$(ADB)" >/dev/null || { echo "error: adb not found"; exit 1; }
	@devices="$$("$(ADB)" devices | awk 'NR>1 && $$2=="device" {print $$1}')"; \
	if [ -z "$$devices" ]; then echo "error: no Android device connected (adb devices)"; exit 1; fi
	"$(ADB)" install -r "$(APK)"
	@echo "Installed Android package $(APP_ID) from $(APK)"

uninstall: uninstall-linux uninstall-android

uninstall-linux: uninstall-gui uninstall-daemon
	rm -rf "$(DESTDIR)$(DOC_DIR)"

uninstall-gui:
	rm -f "$(DESTDIR)$(PREFIX)/bin/mesh-audio-ui" "$(DESTDIR)$(APP_DIR)/$(APP_DESKTOP)" \
		"$(DESTDIR)$(ICON_DIR)/scalable/apps/$(APP_ID).svg" \
		"$(DESTDIR)$(ICON_DIR)/512x512/apps/$(APP_ID).png"
	@echo "Removed mesh-audio-ui, desktop launcher, and icon"

uninstall-daemon:
	@if [ "$(SYSTEMCTL_USER_OK)" = "1" ]; then \
		systemctl --user disable --now mesh-audio.service >/dev/null 2>&1 || true; \
	fi
	rm -f "$(DESTDIR)$(PREFIX)/bin/mesh-audio-linux" "$(SYSTEMD_USER_DIR)/mesh-audio.service"
	@if [ "$(SYSTEMCTL_USER_OK)" = "1" ]; then systemctl --user daemon-reload; fi
	@echo "Removed mesh-audio-linux and systemd unit (config/state/logs kept)"

uninstall-android:
	@command -v "$(ADB)" >/dev/null || { echo "error: adb not found"; exit 1; }
	@"$(ADB)" uninstall "$(APP_ID)" || echo "Android package $(APP_ID) not installed"

update: build install

test:
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	$(CARGO) test --workspace
	./scripts/test-ffi.sh

clean: clean-linux clean-android

clean-linux:
	$(CARGO) clean

clean-android:
	rm -rf "$(ANDROID_DIR)/build" "$(ANDROID_DIR)/app/build" "$(ANDROID_DIR)/.gradle" \
		"$(ANDROID_DIR)/app/src/main/jniLibs"
