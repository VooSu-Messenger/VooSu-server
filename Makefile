.PHONY: run build check

run:
	cargo run -- configs/config.toml

build:
	cargo build --release

check:
	cargo check
