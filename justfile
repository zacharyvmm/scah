set shell := ["bash", "-c"]

default:
    @just --list

build: build-rust build-node build-python build-c
build-rust:
    cargo build --release
build-c:
    cargo build --release -p scah-c
build-node:
    cd crates/bindings/scah-node && bun install && bun run build
build-python:
    cd crates/bindings/scah-python && cargo run --bin stub_gen && uvx maturin build --release
# Profile-guided builds, as releases ship them (needs the llvm-tools component)
build-python-pgo:
    MATURIN="uvx maturin" crates/bindings/pgo/build.sh python target/wheels
build-node-pgo:
    crates/bindings/pgo/build.sh node

dev: dev-rust dev-node dev-python
dev-rust:
    cargo build
dev-node:
    cd crates/bindings/scah-node && bun install && bun run build:debug
dev-python:
    cd crates/bindings/scah-python && cargo run --bin stub_gen && uvx maturin build

test: test-rust test-node test-python test-c test-csharp test-java
test-rust:
    cargo test --all-targets --all-features
    cargo test --release --manifest-path crates/scah-differential/Cargo.toml
test-node:
    cd crates/bindings/scah-node && bun test
test-python:
    cd crates/bindings/scah-python && uv run --with pytest --reinstall-package scah pytest tests/
test-c:
    crates/bindings/scah-c/scripts/smoke-test.sh
test-csharp:
    cargo build -p scah-c
    cd crates/bindings/scah-csharp && dotnet test Scah.Tests
test-java:
    cargo build -p scah-c -p scah-jni
    cd crates/bindings/scah-java && ./mvnw -B verify && ./mvnw -B verify -Dscah.backend=jni

# Regenerate the committed C header after changing the C ABI
header:
    cargo run -p scah-c --features header-gen --bin generate_header

format:
    cargo fmt --all
    cd crates/bindings/scah-node && bun run format

lint:
    cargo clippy --all-targets --all-features -- -D warnings
    cd crates/bindings/scah-node && bun run lint

# Run every comparison benchmark into benches/results, then refresh README tables
bench: bench-preflight bench-rust bench-node bench-python bench-java bench-csharp bench-readme
bench-readme:
    python3 benches/report/report.py readme README.md crates/bindings/scah-python/README.md crates/bindings/scah-node/README.md crates/bindings/scah-java/README.md crates/bindings/scah-csharp/README.md

# Requires cargo-criterion: cargo install cargo-criterion
# One bench per invocation: cargo-criterion forwards repeated --bench flags as `--bench a b c`, which cargo bench rejects
bench-rust:
    rm -f criterion.json
    for bench in speed_bench_simple_all speed_bench_simple_first speed_bench_nested_queries speed_bench_spec_all_links; do \
        cargo criterion -p scah-benches --message-format=json --bench "$bench" >> criterion.json || exit 1; \
    done
    python3 benches/report/report.py import-criterion criterion.json
bench-rust-simple-all:
    cargo bench -p scah-benches --bench speed_bench_simple_all
bench-rust-first:
    cargo bench -p scah-benches --bench speed_bench_simple_first
bench-rust-whatwg:
    cargo bench -p scah-benches --bench speed_bench_spec_all_links
bench-rust-nested:
    cargo bench -p scah-benches --bench speed_bench_nested_queries

# Fail before the hour-long run, not halfway through it
bench-preflight:
    #!/usr/bin/env bash
    missing=0
    for tool in cargo-criterion bun uv python3 dotnet; do
        command -v "$tool" > /dev/null || { echo "missing $tool on PATH" >&2; missing=1; }
    done
    java="${JAVA_HOME:+$JAVA_HOME/bin/}java"
    if ! version=$("$java" -XshowSettings:properties -version 2>&1 | sed -n 's/^ *java.specification.version = //p') || (( ${version:-0} < 22 )); then
        echo "bench-java needs JDK 22 or newer on JAVA_HOME or PATH" >&2; missing=1
    fi
    python3 benches/report/report.py check-input || missing=1
    exit $missing

# Rebuild the bindings in release mode first so they measure the current checkout
bench-node: build-node (bench-node-scenario "simple-all" "10000") (bench-node-scenario "simple-first" "10000") (bench-node-scenario "nested-all" "10000") (bench-node-scenario "whatwg-all-links")
bench-node-scenario scenario size="":
    cd crates/bindings/scah-node && bun benchmark/bench.ts --scenario {{scenario}} --json benchmark/results/{{scenario}}.json
    python3 benches/report/report.py import-pytest crates/bindings/scah-node/benchmark/results/{{scenario}}.json --suite node --scenario {{scenario}} --runtime "bun $(bun --version)" {{ if size != "" { "--size " + size } else { "" } }}

bench-python: bench-python-sync (bench-python-scenario "test_synthetic.py" "simple-all" "10000") (bench-python-scenario "test_synthetic_first.py" "simple-first" "10000") (bench-python-scenario "test_structural.py" "nested-all" "10000") (bench-python-scenario "test_spec.py" "whatwg-all-links")
bench-python-sync:
    cd crates/bindings/scah-python && uv sync --all-extras --reinstall-package scah
bench-python-scenario test scenario size="":
    cd crates/bindings/scah-python && uv run --all-extras pytest benches/{{test}} --benchmark-columns=min,mean,max --benchmark-sort=mean --benchmark-warmup-iterations 5 --benchmark-json benches/{{scenario}}.json
    python3 benches/report/report.py import-pytest crates/bindings/scah-python/benches/{{scenario}}.json --suite python --scenario {{scenario}} {{ if size != "" { "--size " + size } else { "" } }}
    rm crates/bindings/scah-python/benches/{{scenario}}.json

# Needs JDK 22+ (for the Panama backend) on JAVA_HOME or PATH
bench-java:
    cargo build --release -p scah-c -p scah-jni
    cd crates/bindings/scah-java && ./mvnw -B -q install -DskipTests -DskipITs
    cd crates/bindings/scah-java/benchmark && ../mvnw -B -q package
    cd crates/bindings/scah-java/benchmark && "${JAVA_HOME:+$JAVA_HOME/bin/}java" --enable-native-access=ALL-UNNAMED \
        -Dscah.library.dir="$PWD/../../../../target/release" -jar target/benchmarks.jar -foe true -rf json -rff target/jmh.json
    python3 benches/report/report.py import-jmh crates/bindings/scah-java/benchmark/target/jmh.json --size 10000

bench-csharp:
    cargo build --release -p scah-c
    cd crates/bindings/scah-csharp/Scah.Benchmarks && dotnet run -c Release -- --artifacts bin/BenchmarkDotNet.Artifacts
    python3 benches/report/report.py import-benchmarkdotnet crates/bindings/scah-csharp/Scah.Benchmarks/bin/BenchmarkDotNet.Artifacts/results/Scah.Benchmarks.ScrapeBenchmark-report-full.json --size 10000

# Performance gates: compare this checkout against a base revision (x86-64 only)
gate-sibling base="origin/main":
    ./benches/gates/check-sibling-performance.sh {{base}}
gate-text base="origin/main":
    ./benches/gates/check-text-performance.sh {{base}}
gate-bindings base="origin/main":
    ./benches/gates/check-binding-performance.sh {{base}}

# Compare against a base revision over several shuffled code layouts (x86-64 only)
layout-compare base="origin/main" seeds="4":
    ./benches/layout/compare.sh {{base}} {{seeds}}
# List where PGO places the parser's functions (needs the llvm-tools component)
pgo-sections:
    ./benches/layout/pgo-sections.sh
# The specification changes daily, so this fetches an archived copy and checks its hash
download-html-spec-bench:
    mkdir -p benches/bench_data
    curl -L --fail --compressed "$(python3 benches/report/report.py input-url)" -o benches/bench_data/html.spec.whatwg.org.html
    python3 benches/report/report.py check-input

bump new_version:
    just bump-rust "{{new_version}}"
    just bump-node "{{new_version}}"
    just bump-python "{{new_version}}"
    just bump-csharp "{{new_version}}"
    just bump-java "{{new_version}}"
    cargo check
bump-rust new_version:
    sed -E -i.bak 's/^(version = |scah(-[a-z-]+)? = \{ version = )"[^"]*"/\1"{{new_version}}"/' Cargo.toml
    sed -i.bak 's/^scah = "[^"]*"/scah = "{{new_version}}"/' README.md
    rm -f Cargo.toml.bak README.md.bak
bump-node new_version:
    sed -i.bak 's/^  "version": "[^"]*",/  "version": "{{new_version}}",/' crates/bindings/scah-node/package.json
    sed -E -i.bak '/^  "optionalDependencies": \{/,/^  \}/ s/^    ("@zacharymm\/scah-[^"]+": )"[^"]+"(,?)$/    \1"{{new_version}}"\2/' crates/bindings/scah-node/package.json
    rm -f crates/bindings/scah-node/package.json.bak
bump-python new_version:
    sed -i.bak 's/^version = "[^"]*"/version = "{{new_version}}"/' crates/bindings/scah-python/pyproject.toml
    rm -f crates/bindings/scah-python/pyproject.toml.bak
bump-csharp new_version:
    sed -i.bak 's|<Version>[^<]*</Version>|<Version>{{new_version}}</Version>|' crates/bindings/scah-csharp/Scah/Scah.csproj
    rm -f crates/bindings/scah-csharp/Scah/Scah.csproj.bak
bump-java new_version:
    sed -i.bak 's|^  <version>[^<]*</version>|  <version>{{new_version}}</version>|' crates/bindings/scah-java/pom.xml crates/bindings/scah-java/README.md
    rm -f crates/bindings/scah-java/pom.xml.bak crates/bindings/scah-java/README.md.bak
trigger-release new_version:
    git tag -a v{{new_version}} -m "Version {{new_version}} release"
    git push origin v{{new_version}}

code-cov:
    # cargo llvm-cov --html
    cargo llvm-cov
