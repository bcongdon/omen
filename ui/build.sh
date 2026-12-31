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
    examples/party_tent examples/used_van examples/saas_runway examples/port_buffer \
    examples/portfolio_glidepath examples/forecast_sizing \
    tests/corpus/power_contract_composed tests/corpus/offshore_commissioning tests/corpus/prediction_market_kelly \
    tests/corpus/endowment_trajectory \
    tests/decision-theory/01_newcomb tests/decision-theory/02_smoking_lesion \
    tests/decision-theory/03_twin_prisoners_dilemma tests/decision-theory/04_ellsberg_knightian \
    tests/decision-theory/05_clairvoyance_and_real_options tests/decision-theory/06_bayesian_update \
    tests/decision-theory/07_linear_conservation_and_coupling tests/decision-theory/08_imp_and_transparent_newcomb
do
    cp "$root/$model.omn" "$ui/examples/"
    if [ -f "$root/$model.view.js" ]; then cp "$root/$model.view.js" "$ui/examples/"; fi
done
echo "ui/ is ready: $(wc -c < "$ui/omen_wasm.wasm" | tr -d ' ') bytes of wasm, $(ls "$ui/examples"/*.omn | wc -l | tr -d ' ') models"
