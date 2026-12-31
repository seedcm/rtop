# Convenience targets for local development.
.PHONY: build release test check fmt clippy install uninstall run

build:
	cargo build

release:
	cargo build --release

test:
	cargo test

fmt:
	cargo fmt --all

clippy:
	cargo clippy --all-targets -- -D warnings

check: fmt clippy test

install: release
	cargo install --path . --locked
	install -Dm755 target/release/rtop $(HOME)/.local/bin/rtop
	install -Dm755 target/release/rtop-mem-helper $(HOME)/.local/bin/rtop-mem-helper
	install -Dm755 target/release/rtop-audit-helper $(HOME)/.local/bin/rtop-audit-helper
	install -Dm755 target/release/rtop-netcap-helper $(HOME)/.local/bin/rtop-netcap-helper
	install -Dm755 target/release/rtop-ebpf-helper $(HOME)/.local/bin/rtop-ebpf-helper

uninstall:
	cargo uninstall rtop

run:
	cargo run --
