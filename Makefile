# Convenience targets for local development.
.PHONY: build release test check fmt clippy install uninstall run

# Where `make install` puts the binaries. Override with `make install PREFIX=/usr/local`.
PREFIX ?= $(HOME)/.local
BINDIR ?= $(PREFIX)/bin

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
	install -Dm755 target/release/rtop $(DESTDIR)$(BINDIR)/rtop
	install -Dm755 target/release/rtop-mem-helper $(DESTDIR)$(BINDIR)/rtop-mem-helper
	install -Dm755 target/release/rtop-audit-helper $(DESTDIR)$(BINDIR)/rtop-audit-helper
	install -Dm755 target/release/rtop-netcap-helper $(DESTDIR)$(BINDIR)/rtop-netcap-helper
	install -Dm755 target/release/rtop-ebpf-helper $(DESTDIR)$(BINDIR)/rtop-ebpf-helper

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/rtop $(DESTDIR)$(BINDIR)/rtop-mem-helper $(DESTDIR)$(BINDIR)/rtop-audit-helper $(DESTDIR)$(BINDIR)/rtop-netcap-helper $(DESTDIR)$(BINDIR)/rtop-ebpf-helper

run:
	cargo run --
