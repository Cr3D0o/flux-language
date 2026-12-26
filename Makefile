.PHONY: build test check clean install bench profile-bench release-check

CARGO ?= cargo
FLUXC := ./target/release/fluxc

build:
	$(CARGO) build --release --locked

test: build
	$(CARGO) test --release --locked
	python3 -u tests/run.py

check:
	$(CARGO) check

install:
	./scripts/install.sh

profile-bench:
	python3 -u benchmarks/profile/run.py --out benchmarks/results/profile_part10.json

bench:
	python3 -u benchmarks/run.py --out benchmarks/results/cpu_part10.json
	python3 -u benchmarks/stdlib/run.py --out benchmarks/results/stdlib_part10.json
	python3 -u benchmarks/concurrency/run.py --rebuild --out benchmarks/results/concurrency_part10.json
	python3 -u benchmarks/gpu/run.py --trials 3 --out benchmarks/results/gpu_part10.json
	python3 -u benchmarks/profile/run.py --out benchmarks/results/profile_part10.json
	python3 -u benchmarks/game/run.py --out benchmarks/results/part10_game.json
	python3 -u benchmarks/part11/run.py --out benchmarks/results/part11_language.json
	python3 benchmarks/release_report.py

release-check: test
	$(FLUXC) version
	$(FLUXC) doctor

clean:
	$(CARGO) clean
