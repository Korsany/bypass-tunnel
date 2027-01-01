#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
AR="$ROOT/android-rust"
DIST="$ROOT/dist"
SDK="${ANDROID_HOME:-/opt/android-sdk}"
NDK="$SDK/ndk/28.2.13676358"
NDK_BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
BT="$SDK/build-tools/36.0.0"
PLATFORM="$SDK/platforms/android-36/android.jar"
AAR="$ROOT/android/app/libs/core.aar"
OUT_APK="$DIST/BypassTunnel-v1.5.1-rust-arm64.apk"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "[1/6] Building libbypass_rust.so (aarch64-linux-android)..."
CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android24-clang" \
AR_aarch64_linux_android="$NDK_BIN/llvm-ar" \
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android24-clang" \
cargo build --manifest-path "$AR/rust/Cargo.toml" --release --target aarch64-linux-android

RUST_SO="$AR/rust/target/aarch64-linux-android/release/libbypass_rust.so"
ls -lh "$RUST_SO"

echo "[2/6] Extracting core.aar..."
mkdir -p "$WORK/aar"
unzip -oq "$AAR" classes.jar jni/arm64-v8a/libgojni.so -d "$WORK/aar"

echo "[3/6] Compiling resources (aapt2)..."
mkdir -p "$WORK/res/values" "$WORK/res/drawable" "$WORK/res/layout" "$WORK/res/xml" "$WORK/res/mipmap-anydpi" "$WORK/res/mipmap-anydpi-v26" "$WORK/assets"
cp -f "$AR/res/values/"*.xml "$WORK/res/values/"
cp -f "$ROOT/android/app/src/main/res/drawable/ic_launcher_"*.xml "$WORK/res/drawable/"
cp -f "$ROOT/android/app/src/main/res/drawable/ic_home.xml" "$WORK/res/drawable/"
cp -f "$ROOT/android/app/src/main/res/drawable/ic_auto.xml" "$WORK/res/drawable/"
cp -f "$ROOT/android/app/src/main/res/drawable/ic_pro.xml" "$WORK/res/drawable/"
cp -f "$ROOT/android/app/src/main/res/drawable/ic_shield.xml" "$WORK/res/drawable/"
cp -f "$ROOT/android/app/src/main/res/drawable/bg_widget_"*.xml "$WORK/res/drawable/"
cp -f "$ROOT/android/app/src/main/res/drawable/ic_widget_switch_"*.xml "$WORK/res/drawable/"
cp -f "$ROOT/android/app/src/main/res/layout/widget_"*.xml "$WORK/res/layout/"
cp -f "$ROOT/android/app/src/main/res/xml/widget_"*_info.xml "$WORK/res/xml/"
cp -f "$ROOT/android/app/src/main/res/mipmap-anydpi/ic_launcher"*.xml "$WORK/res/mipmap-anydpi/"
cp -f "$ROOT/android/app/src/main/res/mipmap-anydpi-v26/ic_launcher"*.xml "$WORK/res/mipmap-anydpi-v26/"
cp -f "$ROOT/android/app/src/main/assets/awg-configs-base.zip" "$WORK/assets/"

mkdir -p "$WORK/compiled" "$WORK/gen"
aapt2 compile --dir "$WORK/res" -o "$WORK/compiled/res.zip"
aapt2 link \
  -I "$PLATFORM" \
  --manifest "$AR/AndroidManifest.xml" \
  -A "$WORK/assets" \
  --java "$WORK/gen" \
  --auto-add-overlay \
  -o "$WORK/unsigned.apk" \
  "$WORK/compiled/res.zip"

echo "[4/6] Compiling Java & DEX (javac + d8)..."
mkdir -p "$WORK/classes" "$WORK/dex" "$WORK/gen/dev/bypasstunnel/rust"
python3 -c '
import os
props = {}
p = "'"$ROOT"'/android/telemetry.properties"
if os.path.isfile(p):
    with open(p, "r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            k, v = line.split("=", 1)
            props[k.strip()] = v.strip().replace("\\", "\\\\").replace("\"", "\\\"")
base = props.get("url", "")
fpath = props.get("feedbackPath", "")
with open("'"$WORK"'/gen/dev/bypasstunnel/rust/RustTelemetryConfig.java", "w", encoding="utf-8") as out:
    out.write("package dev.bypasstunnel.rust;\n")
    out.write("public final class RustTelemetryConfig {\n")
    out.write("    public static final String STATS_BASE = \"" + base + "\";\n")
    out.write("    public static final String STATS_F = \"" + fpath + "\";\n")
    out.write("}\n")
'
javac --release 17 -cp "$PLATFORM:$WORK/aar/classes.jar" -d "$WORK/classes" \
  "$AR/java/dev/bypasstunnel/rust/"*.java \
  "$WORK/gen/dev/bypasstunnel/rust/RustTelemetryConfig.java" \
  "$WORK/gen/dev/bypasstunnel/app/rust/R.java"

"$BT/d8" --release --min-api 24 --lib "$PLATFORM" \
  --output "$WORK/dex" \
  $(find "$WORK/classes" -name '*.class') \
  "$WORK/aar/classes.jar"

echo "[5/6] Packing APK (deflated native libs)..."
mkdir -p "$WORK/pack/lib/arm64-v8a"
cp -f "$WORK/dex/classes.dex" "$WORK/pack/classes.dex"
cp -f "$RUST_SO" "$WORK/pack/lib/arm64-v8a/libbypass_rust.so"
cp -f "$WORK/aar/jni/arm64-v8a/libgojni.so" "$WORK/pack/lib/arm64-v8a/libgojni.so"
python3 -c '
import os, zipfile
apk, pack = "'"$WORK"'/unsigned.apk", "'"$WORK"'/pack"
with zipfile.ZipFile(apk, "a", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for root, _, files in os.walk(pack):
        for f in files:
            full = os.path.join(root, f)
            arc = os.path.relpath(full, pack)
            z.write(full, arc)
'

echo "[6/6] Aligning & signing APK..."
zipalign -f -p 4 "$WORK/unsigned.apk" "$WORK/aligned.apk"
mkdir -p "$DIST"

KS_PROPS="$ROOT/android/keystore.properties"
if [[ -f "$KS_PROPS" ]]; then
  STORE_FILE="$(sed -n 's/^storeFile=//p' "$KS_PROPS" | head -n1 | tr -d '\r')"
  STORE_PASS="$(sed -n 's/^storePassword=//p' "$KS_PROPS" | head -n1 | tr -d '\r')"
  KEY_ALIAS="$(sed -n 's/^keyAlias=//p' "$KS_PROPS" | head -n1 | tr -d '\r')"
  KEY_PASS="$(sed -n 's/^keyPassword=//p' "$KS_PROPS" | head -n1 | tr -d '\r')"
  if [[ "$STORE_FILE" != /* ]]; then
    STORE_FILE="$ROOT/android/app/$STORE_FILE"
  fi
  apksigner sign \
    --ks "$STORE_FILE" \
    --ks-key-alias "$KEY_ALIAS" \
    --ks-pass "pass:$STORE_PASS" \
    --key-pass "pass:$KEY_PASS" \
    --out "$OUT_APK" \
    "$WORK/aligned.apk"
else
  echo "Missing keystore.properties — cannot sign release APK" >&2
  exit 1
fi

apksigner verify "$OUT_APK"
ls -lh "$OUT_APK"
