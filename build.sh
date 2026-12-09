#!/usr/bin/env bash
# Compile les plugins en WebAssembly (wasm32-wasip2) et crée dist/<id>-<version>.oiplugin.
#   ./build.sh              # tous les plugins
#   ./build.sh mapstruct    # seulement ceux-là (noms des dossiers de plugins/)
set -euo pipefail
cd "$(dirname "$0")"
field() { sed -n "s/^$2 = \"\(.*\)\"/\1/p" "$1" | head -1; }

plugins=("$@")
if [ ${#plugins[@]} -eq 0 ]; then
    for d in plugins/*/; do plugins+=("$(basename "$d")"); done
fi

rustup target list --installed | grep -qx wasm32-wasip2 || rustup target add wasm32-wasip2
args=()
for p in "${plugins[@]}"; do args+=(-p "$(field "plugins/$p/Cargo.toml" name)"); done
cargo build --release --target wasm32-wasip2 "${args[@]}"

mkdir -p dist
for p in "${plugins[@]}"; do
    id=$(field "plugins/$p/plugin.toml" id)
    version=$(field "plugins/$p/plugin.toml" version)
    crate=$(field "plugins/$p/Cargo.toml" name)
    stage=$(mktemp -d)
    mkdir -p "$stage/dist"
    cp "plugins/$p/plugin.toml" LICENSE "$stage/"
    [ -d "plugins/$p/icons" ] && cp -r "plugins/$p/icons" "$stage/"
    cp "target/wasm32-wasip2/release/${crate//-/_}.wasm" "$stage/dist/plugin.wasm"
    rm -f "dist/$id-$version.oiplugin"
    (cd "$stage" && zip -q -r "$OLDPWD/dist/$id-$version.oiplugin" .)
    rm -rf "$stage"
    echo "Paquet créé : dist/$id-$version.oiplugin"
done
