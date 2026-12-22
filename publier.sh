#!/bin/sh
# Prépare une version : changer d'abord le numéro dans Cargo.toml et assets/folio.rc.
# Les Folio déjà installés comparent dist/version.txt à leur propre numéro.
set -e
cd "$(dirname "$0")"
unset FOLIO_MAJ
cargo build --release
cp target/x86_64-pc-windows-gnu/release/Folio.exe dist/Folio.exe
{ sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1; sha256sum dist/Folio.exe | cut -d' ' -f1; } > dist/version.txt
cat dist/version.txt
