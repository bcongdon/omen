#!/bin/sh
# Rebuild the engine and refresh the bundled models. Everything else in ui/ is static.
#   ./build.sh            build, then: python3 -m http.server -b 127.0.0.1 8000
set -eu
ui=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$ui")

# Every browser since early 2023 runs fixed-width SIMD, whose results are those of
# plain arithmetic. A host without it can build the same crate with no flag.
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C target-feature=+simd128"
cargo build --manifest-path "$root/Cargo.toml" --target wasm32-unknown-unknown --release -p omen-wasm
target=${CARGO_TARGET_DIR:-$root/target}
cp "$target/wasm32-unknown-unknown/release/omen_wasm.wasm" "$ui/omen_wasm.wasm"

mkdir -p "$ui/examples"
for model in \
    corpus/power_contract_composed corpus/offshore_commissioning corpus/prediction_market_kelly \
    corpus/endowment_trajectory \
    decision-theory/01_newcomb decision-theory/04_ellsberg_knightian \
    decision-theory/05_clairvoyance_and_real_options decision-theory/08_imp_and_transparent_newcomb
do
    cp "$root/tests/$model.omn" "$ui/examples/"
done
echo "ui/ is ready: $(wc -c < "$ui/omen_wasm.wasm" | tr -d ' ') bytes of wasm, $(ls "$ui/examples" | wc -l | tr -d ' ') models"
