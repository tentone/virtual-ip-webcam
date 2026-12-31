export PATH := $(HOME)/.cargo/bin:$(PATH)

.PHONY: run build test test-live
run:
	cargo run --locked

build:
	cargo build --locked

test:
	cargo test --locked

test-live:
	cargo test --locked live_preview -- --ignored

.PHONY: deb
deb:
	cargo build --locked --release
	./debian/package "$$TAG"
