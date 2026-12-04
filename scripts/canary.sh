#!/usr/bin/env bash
# G13: inject violations, assert each gate piece goes red, always restore files.
set -u
cd "$(dirname "$0")/../app"
L=crates/fcard-logic; J=crates/extras/java
FILES="$L/src/lib.rs $L/Cargo.toml $J/Cargo.toml Cargo.lock"
B=$(mktemp -d)
for f in $FILES; do mkdir -p "$B/$(dirname "$f")"; cp "$f" "$B/$f"; done
restore() { for f in $FILES; do cp "$B/$f" "$f"; done; rm -rf "$B"; }
trap restore EXIT INT TERM

fail=0
expect_red() { # name, command...
  local name=$1; shift
  if "$@" >/dev/null 2>&1; then echo "NOT CAUGHT: $name"; fail=1; else echo "caught:     $name"; fi
  restore_files
}
restore_files() { for f in $FILES; do cp "$B/$f" "$f"; done; }
lint() { printf '\n%s\n' "$1" >> $L/src/lib.rs; }
clippy() { cargo clippy --offline -p fcard-logic --all-targets -- -D warnings; }

lint 'pub fn c(o: Option<u8>) -> u8 { o.unwrap() }';                 expect_red "unwrap" clippy
lint 'pub fn c(v: &[u8]) -> u8 { v[0] }';                            expect_red "v[0]" clippy
lint 'pub fn c(s: &str) -> &str { &s[1..] }';                        expect_red "&s[1..]" clippy
lint '#[allow(dead_code)] fn c() {}';                                expect_red "#[allow] without reason" clippy
lint 'pub fn c() { let _ = std::fs::read("x"); }';                    expect_red "std::fs::read in fcard-logic" clippy
printf '\n[dependencies.gpui-kit]\nversion = "=0.12.0"\n' >> $L/Cargo.toml
expect_red "gpui-kit dependency in fcard-logic" bash -c 'cargo deny check bans'
printf 'fcard-extra-tree = { path = "../tree" }\n' >> $J/Cargo.toml
expect_red "extra depends on extra" bash -c 'cargo deny check bans'

[ $fail = 0 ] && echo "canary OK" || { echo "canary FAILED"; exit 1; }
