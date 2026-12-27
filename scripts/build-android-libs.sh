#!/usr/bin/env bash
# Compile la partie Rust pour chaque type de processeur Android.
# Demande ANDROID_NDK_HOME et les cibles rustup correspondantes.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=$(echo "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin)
out=android/app/src/main/jniLibs
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/aarch64-linux-android26-clang"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$bin/armv7a-linux-androideabi26-clang"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$bin/x86_64-linux-android26-clang"
# Pages de 16 Ko, exigées par les téléphones récents.
export RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
cargo build --release --locked -p mirotel-android \
  --target aarch64-linux-android --target armv7-linux-androideabi --target x86_64-linux-android
for pair in aarch64-linux-android:arm64-v8a armv7-linux-androideabi:armeabi-v7a x86_64-linux-android:x86_64; do
  mkdir -p "$out/${pair#*:}"
  cp "target/${pair%%:*}/release/libmirotel.so" "$out/${pair#*:}/"
done
