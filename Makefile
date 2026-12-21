.PHONY: build test check clean install bench release-check

CARGO ?= cargo
FLUXC := ./target/release/fluxc

build:
	$(CARGO) build --release

test: build
	$(CARGO) test --release
	python3 -u tests/run.py

check:
	$(CARGO) check

install:
	./scripts/install.sh

bench:
	python3 benchmarks/profile/run.py

release-check: test
	$(FLUXC) version
	$(FLUXC) doctor

clean:
	$(CARGO) clean
