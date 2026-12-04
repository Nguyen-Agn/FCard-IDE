APP := --manifest-path app/Cargo.toml
.PHONY: check ci fmt setup canary

check:
	cargo fmt $(APP) --all --check
	cargo clippy $(APP) --workspace --all-targets -- -D warnings
	cargo test $(APP) --workspace
	cd app && cargo deny check
	@! grep -riE 'java|jdtls|maven' app/crates/fcard-core || { echo 'K5: fcard-core must not mention java/jdtls/maven'; exit 1; }

# TODO: add cargo llvm-cov and cargo fuzz once fuzz targets exist.
ci: check
	cargo build $(APP) --release

fmt:
	cargo fmt $(APP) --all

setup:
	git config core.hooksPath .githooks
	cargo install --locked cargo-deny

canary:
	bash scripts/canary.sh
