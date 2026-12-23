#!/usr/bin/env bash
# Every static check, for this and future components. Run before pushing; CI runs the same.
# New crates are found automatically (any directory with a Cargo.toml).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export RUSTC_BOOTSTRAP=1
FEATURES=-Zbuild-std-features=compiler-builtins-mem

echo "== no third-party crates"
if git grep -nE '^source = ' -- '*Cargo.lock'; then
  echo "error: a dependency comes from outside this repository" >&2; exit 1
fi

# The kernel embeds the user programs, so build before linting it.
bash build.sh >/dev/null

mapfile -t crates < <(git ls-files --cached --others --exclude-standard '*Cargo.toml' | xargs -n1 dirname)
for c in "${crates[@]}"; do
  echo "== fmt $c"
  cargo fmt --check --manifest-path "$c/Cargo.toml"
done

echo "== host tests and lint"
cargo test --lib --tests
cargo clippy --lib --tests -- -D warnings

for t in aarch64-unknown-none-softfloat armv7a-none-eabi; do
  for c in "${crates[@]}"; do
    std=core,compiler_builtins; [[ $c == . ]] && std=core,alloc,compiler_builtins
    echo "== clippy $c $t"
    cargo clippy --release --bins --manifest-path "$c/Cargo.toml" \
      --target-dir "target/lint/${c//./root}" --target "$t" \
      -Zbuild-std=$std "$FEATURES" -- -D warnings
  done
done
echo "all checks passed"
