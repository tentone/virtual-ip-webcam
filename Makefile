export PATH := $(HOME)/.cargo/bin:$(PATH)
LOCAL_PC := $(CURDIR)/.local/dev/usr/lib/x86_64-linux-gnu/pkgconfig
ifneq ($(wildcard $(LOCAL_PC)),)
export PKG_CONFIG_PATH := $(LOCAL_PC):$(PKG_CONFIG_PATH)
endif

RATTLE := .local/rattle/rattle/build/rattle

.PHONY: run setup build gui test test-live
run: build
	./build/virtual-ip-webcam

build: gui build/camera

gui:
	cargo build --locked
	install -D target/debug/virtual-ip-webcam build/virtual-ip-webcam

setup: $(RATTLE)

$(RATTLE): scripts/setup
	./scripts/setup

build/camera: src/camera.rt scripts/build-camera $(RATTLE)
	./scripts/build-camera

test: build/camera
	cargo test --locked

test-live: build/camera
	cargo test --locked -- --include-ignored
