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

# The workspaces: kernel (root), user programs, bootloader.
workspaces=(. userspace boot)
for w in "${workspaces[@]}"; do
  echo "== fmt $w"
  cargo fmt --all --check --manifest-path "$w/Cargo.toml"
done

echo "== host tests and lint"
# .cargo/config.toml makes the bare-metal target the default, so name the host.
host="$(rustc -vV | sed -n 's/^host: //p')"
cargo test --target "$host" --lib --tests
cargo clippy --target "$host" --lib --tests -- -D warnings
cargo test --manifest-path userspace/Cargo.toml --target-dir target/host-user \
  --target "$host" -p libos
cargo clippy --manifest-path userspace/Cargo.toml --target-dir target/host-user \
  --target "$host" -p libos --lib --tests -- -D warnings

for t in aarch64-unknown-none-softfloat armv7a-none-eabi; do
  for w in "${workspaces[@]}"; do
    std=core,compiler_builtins; [[ $w == . ]] && std=core,alloc,compiler_builtins
    echo "== clippy $w $t"
    cargo clippy --release --workspace --bins --manifest-path "$w/Cargo.toml" \
      --target-dir "target/lint/${w//./root}" --target "$t" \
      -Zbuild-std=$std "$FEATURES" -- -D warnings
  done
done
echo "all checks passed"
