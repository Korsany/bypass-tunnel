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
# RELEASE=1 builds the update for the main app (same package and key).
RELEASE="${RELEASE:-0}"
VERSION_NAME="${VERSION_NAME:-1.6.0}"
VERSION_CODE="${VERSION_CODE:-27}"
if [[ "$RELEASE" == 1 ]]; then
  PKG=dev.bypasstunnel.app
  OUT_APK="$DIST/BypassTunnel-v$VERSION_NAME-rustcore-arm64.apk"
else
  PKG=dev.bypasstunnel.app.rust
  OUT_APK="$DIST/BypassTunnel-v1.5.1-rustcore-arm64.apk"
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "[1/5] Building pure-Rust libbypass_rust.so (UI + bypass-core, no Go!)..."
if [[ "$RELEASE" == 1 ]]; then
  export BYPASS_APP_VERSION="$VERSION_NAME"
else
  unset BYPASS_APP_VERSION
fi
CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android24-clang" \
AR_aarch64_linux_android="$NDK_BIN/llvm-ar" \
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android24-clang" \
cargo +1.97.0 build \
  --manifest-path "$AR/rust/Cargo.toml" \
  --release \
  --features rustcore \
  --target aarch64-linux-android

RUST_SO="$AR/rust/target/aarch64-linux-android/release/libbypass_rust.so"
ls -lh "$RUST_SO"

echo "[2/5] Compiling resources (aapt2)..."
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
cp -r "$AR/java" "$WORK/java"
cp "$AR/AndroidManifest.xml" "$WORK/AndroidManifest.xml"
if [[ "$RELEASE" == 1 ]]; then
  sed -i "s/dev\.bypasstunnel\.app\.rust/$PKG/g" "$WORK/AndroidManifest.xml" "$WORK/java/dev/bypasstunnel/rust/"*.java
  sed -i "s/APP_VER = \"[^\"]*\"/APP_VER = \"$VERSION_NAME\"/" "$WORK/java/dev/bypasstunnel/rust/MainActivity.java"
  sed -i "s/android:versionCode=\"[0-9]*\"/android:versionCode=\"$VERSION_CODE\"/; s/android:versionName=\"[^\"]*\"/android:versionName=\"$VERSION_NAME\"/; s/Bypass Rust/Bypass/g" "$WORK/AndroidManifest.xml"
  sed -i 's/Bypass Tunnel Rust/Bypass Tunnel/' "$WORK/res/values/strings.xml"
  # Keeps the home screen shortcut of the Kotlin app working.
  sed -i 's|</application>|    <activity-alias android:name="dev.bypasstunnel.app.MainActivity" android:targetActivity="dev.bypasstunnel.rust.MainActivity" android:exported="true">\n            <intent-filter><action android:name="android.intent.action.MAIN" /><category android:name="android.intent.category.LAUNCHER" /></intent-filter>\n        </activity-alias>\n    </application>|' "$WORK/AndroidManifest.xml"
  # ...and leaves exactly one launcher entry.
  sed -i '0,/android.intent.category.LAUNCHER/{/android.intent.category.LAUNCHER/d}' "$WORK/AndroidManifest.xml"
fi
aapt2 compile --dir "$WORK/res" -o "$WORK/compiled/res.zip"
aapt2 link \
  -I "$PLATFORM" \
  --manifest "$WORK/AndroidManifest.xml" \
  -A "$WORK/assets" \
  --java "$WORK/gen" \
  --auto-add-overlay \
  -o "$WORK/unsigned.apk" \
  "$WORK/compiled/res.zip"

echo "[3/5] Compiling Java & DEX (no core.aar)..."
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
javac --release 17 -cp "$PLATFORM" -d "$WORK/classes" \
  "$WORK/java/core/"*.java \
  "$WORK/java/dev/bypasstunnel/rust/"*.java \
  "$WORK/gen/dev/bypasstunnel/rust/RustTelemetryConfig.java" \
  "$WORK/gen/${PKG//.//}/R.java"

"$BT/d8" --release --min-api 24 --lib "$PLATFORM" \
  --output "$WORK/dex" \
  $(find "$WORK/classes" -name '*.class')

echo "[4/5] Packing APK (pure Rust, deflated native lib)..."
mkdir -p "$WORK/pack/lib/arm64-v8a"
cp -f "$WORK/dex/classes.dex" "$WORK/pack/classes.dex"
cp -f "$RUST_SO" "$WORK/pack/lib/arm64-v8a/libbypass_rust.so"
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

echo "[5/5] Aligning & signing APK..."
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
