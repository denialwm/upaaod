#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
WS_DIR="$APP_DIR"

RELEASE_MODE=0

usage() {
    cat <<'EOF'
Usage: android/build.sh [--release]

Builds the UpaAOD Android APK (arm64-v8a) with 16 KB ELF page alignment.

Modes:
  (default)   Build a debug-signed development APK.
  --release   Build a release-signed APK. Requires:
                UPAAOD_KEYSTORE       Path to release keystore (.jks / .p12)
                UPAAOD_KEY_ALIAS      Key alias inside the keystore
                UPAAOD_KEYSTORE_PASS  Keystore password
                UPAAOD_KEY_PASS       Key password

Environment discovery / overrides:
  ANDROID_SDK_ROOT / ANDROID_HOME   Android SDK root directory
  ANDROID_NDK_ROOT / ANDROID_NDK_HOME  Android NDK root directory
  ANDROID_PLATFORM_JAR              Explicit path to android.jar (API 35+)
  ANDROID_NDK_CLANG                 Explicit path to aarch64-linux-android26-clang
  AAPT2, D8, ZIPALIGN, APKSIGNER    Explicit paths to Android build-tools binaries
  APK_OUT                           Override output APK path
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --release)
            RELEASE_MODE=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "ERROR: Unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

die() {
    echo "ERROR: $*" >&2
    exit 1
}

# Detect standard Android SDK root if not explicitly configured.
SDK="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"
if [ -z "$SDK" ]; then
    for candidate in "$HOME/Android/Sdk" "/opt/android-sdk" "/usr/lib/android-sdk"; do
        if [ -d "$candidate" ]; then
            SDK="$candidate"
            break
        fi
    done
fi

latest_dir() {
    local base="$1"
    if [ -d "$base" ]; then
        find "$base" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -n 1 || true
    fi
}

BUILD_TOOLS=""
if [ -n "$SDK" ] && [ -d "$SDK/build-tools" ]; then
    BUILD_TOOLS="$(latest_dir "$SDK/build-tools")"
fi

resolve_tool() {
    local override="$1"
    local tool_name="$2"
    if [ -n "$override" ]; then
        if [ -x "$override" ]; then
            printf '%s\n' "$override"
            return 0
        fi
        die "Configured $tool_name override does not exist or is not executable: $override"
    fi
    if [ -n "$BUILD_TOOLS" ] && [ -x "$BUILD_TOOLS/$tool_name" ]; then
        printf '%s\n' "$BUILD_TOOLS/$tool_name"
        return 0
    fi
    if command -v "$tool_name" >/dev/null 2>&1; then
        command -v "$tool_name"
        return 0
    fi
    return 1
}

resolve_platform_jar() {
    if [ -n "${ANDROID_PLATFORM_JAR:-}" ]; then
        if [ -f "$ANDROID_PLATFORM_JAR" ]; then
            printf '%s\n' "$ANDROID_PLATFORM_JAR"
            return 0
        fi
        die "Configured ANDROID_PLATFORM_JAR does not exist: $ANDROID_PLATFORM_JAR"
    fi
    if [ -n "$SDK" ] && [ -f "$SDK/platforms/android-35/android.jar" ]; then
        printf '%s\n' "$SDK/platforms/android-35/android.jar"
        return 0
    fi
    if [ -n "$SDK" ] && [ -d "$SDK/platforms" ]; then
        local latest_jar
        latest_jar="$(find "$SDK/platforms" -mindepth 2 -maxdepth 2 -name android.jar 2>/dev/null | sort -V | tail -n 1 || true)"
        if [ -n "$latest_jar" ] && [ -f "$latest_jar" ]; then
            printf '%s\n' "$latest_jar"
            return 0
        fi
    fi
    return 1
}

resolve_ndk_clang() {
    if [ -n "${ANDROID_NDK_CLANG:-}" ]; then
        if [ -x "$ANDROID_NDK_CLANG" ]; then
            printf '%s\n' "$ANDROID_NDK_CLANG"
            return 0
        fi
        die "Configured ANDROID_NDK_CLANG does not exist or is not executable: $ANDROID_NDK_CLANG"
    fi

    local ndk_roots=()
    [ -n "${ANDROID_NDK_ROOT:-}" ] && ndk_roots+=("$ANDROID_NDK_ROOT")
    [ -n "${ANDROID_NDK_HOME:-}" ] && ndk_roots+=("$ANDROID_NDK_HOME")
    if [ -n "$SDK" ] && [ -d "$SDK/ndk" ]; then
        local latest_ndk
        latest_ndk="$(latest_dir "$SDK/ndk")"
        [ -n "$latest_ndk" ] && ndk_roots+=("$latest_ndk")
    fi
    if [ -n "$SDK" ] && [ -d "$SDK/ndk-bundle" ]; then
        ndk_roots+=("$SDK/ndk-bundle")
    fi

    local host_tags=("linux-x86_64" "darwin-arm64" "darwin-x86_64")
    local root tag candidate
    for root in "${ndk_roots[@]}"; do
        for tag in "${host_tags[@]}"; do
            candidate="$root/toolchains/llvm/prebuilt/$tag/bin/aarch64-linux-android26-clang"
            if [ -x "$candidate" ]; then
                printf '%s\n' "$candidate"
                return 0
            fi
        done
    done
    return 1
}

CACHE_DIR="${HOME}/.cache/upaaod-android"
BUILD_DIR="$CACHE_DIR/build"
OUT_DIR="$CACHE_DIR/out"
DEBUG_KEYSTORE="$CACHE_DIR/debug.keystore"

if [ "$RELEASE_MODE" -eq 1 ]; then
    [ -n "${UPAAOD_KEYSTORE:-}" ] || die "--release requires UPAAOD_KEYSTORE to be set (refusing to sign release build with a debug keystore)."
    [ -n "${UPAAOD_KEY_ALIAS:-}" ] || die "--release requires UPAAOD_KEY_ALIAS to be set."
    [ -n "${UPAAOD_KEYSTORE_PASS:-}" ] || die "--release requires UPAAOD_KEYSTORE_PASS to be set."
    [ -n "${UPAAOD_KEY_PASS:-}" ] || die "--release requires UPAAOD_KEY_PASS to be set."
    [ -f "$UPAAOD_KEYSTORE" ] || die "Release keystore does not exist: $UPAAOD_KEYSTORE"
    if [ "$UPAAOD_KEYSTORE" = "$DEBUG_KEYSTORE" ] || [[ "$(basename "$UPAAOD_KEYSTORE")" == *debug* ]]; then
        die "Refusing to sign a --release build with a debug keystore: $UPAAOD_KEYSTORE"
    fi
    APK_OUT="${APK_OUT:-$OUT_DIR/upaaod-android-release.apk}"
else
    APK_OUT="${APK_OUT:-$OUT_DIR/upaaod-android.apk}"
fi

# Validate host tools first.
command -v cargo >/dev/null 2>&1 || die "cargo not found in PATH. Install Rust via rustup."
command -v javac >/dev/null 2>&1 || die "javac not found in PATH. Install JDK 11+."
command -v zip >/dev/null 2>&1 || die "zip not found in PATH. Install the zip package."
if [ "$RELEASE_MODE" -eq 0 ]; then
    command -v keytool >/dev/null 2>&1 || die "keytool not found in PATH (required to generate debug keystore)."
fi

PLATFORM_JAR="$(resolve_platform_jar)" || die \
    "Android platform jar not found. Set ANDROID_SDK_ROOT (with platforms/android-35 installed) or ANDROID_PLATFORM_JAR."
NDK_CLANG="$(resolve_ndk_clang)" || die \
    "Android NDK clang (aarch64-linux-android26-clang) not found. Set ANDROID_NDK_ROOT, ANDROID_SDK_ROOT (with ndk installed), or ANDROID_NDK_CLANG."
AAPT2="$(resolve_tool "${AAPT2:-}" aapt2)" || die \
    "aapt2 not found. Set ANDROID_SDK_ROOT (with build-tools installed) or AAPT2."
D8="$(resolve_tool "${D8:-}" d8)" || die \
    "d8 not found. Set ANDROID_SDK_ROOT (with build-tools installed) or D8."
ZIPALIGN="$(resolve_tool "${ZIPALIGN:-}" zipalign)" || die \
    "zipalign not found. Set ANDROID_SDK_ROOT (with build-tools installed) or ZIPALIGN."
APKSIGNER="$(resolve_tool "${APKSIGNER:-}" apksigner)" || die \
    "apksigner not found. Set ANDROID_SDK_ROOT (with build-tools installed) or APKSIGNER."

if [ "$RELEASE_MODE" -eq 0 ]; then
    echo "========================================================================"
    echo "WARNING: Building a DEBUG-SIGNED APK (development only)."
    echo "         Pass --release with UPAAOD_KEYSTORE env vars for production."
    echo "========================================================================"
fi

mkdir -p "$BUILD_DIR/res_flat" "$BUILD_DIR/gen" "$BUILD_DIR/obj" "$BUILD_DIR/dex" "$BUILD_DIR/apk_stage/lib/arm64-v8a" "$OUT_DIR"

TARGET_DIR="${CARGO_TARGET_DIR:-$WS_DIR/target}"

echo "==> Building libupaaod.so (aarch64-linux-android, release, 16 KB ELF page alignment)"
(
    cd "$WS_DIR"
    RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384" \
        CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_CLANG" \
        cargo build --locked -p upaaod --lib --target aarch64-linux-android --release
)
cp "$TARGET_DIR/aarch64-linux-android/release/libupaaod.so" "$BUILD_DIR/apk_stage/lib/arm64-v8a/libupaaod.so"

echo "==> Compiling Android resources (aapt2)"
rm -rf "$BUILD_DIR/res_flat" "$BUILD_DIR/gen" "$BUILD_DIR/obj" "$BUILD_DIR/dex"
mkdir -p "$BUILD_DIR/res_flat" "$BUILD_DIR/gen" "$BUILD_DIR/obj" "$BUILD_DIR/dex"

"$AAPT2" compile --dir "$SCRIPT_DIR/res" -o "$BUILD_DIR/res_flat/resources.zip"
"$AAPT2" link \
    -I "$PLATFORM_JAR" \
    --manifest "$SCRIPT_DIR/AndroidManifest.xml" \
    --java "$BUILD_DIR/gen" \
    -o "$BUILD_DIR/unaligned.apk" \
    "$BUILD_DIR/res_flat/resources.zip"

echo "==> Compiling Java sources (javac --release 11)"
mapfile -t JAVA_FILES < <(find "$SCRIPT_DIR/src" "$BUILD_DIR/gen" -name '*.java')
javac --release 11 -classpath "$PLATFORM_JAR" -d "$BUILD_DIR/obj" "${JAVA_FILES[@]}"

echo "==> Dexing bytecode (d8)"
mapfile -t CLASS_FILES < <(find "$BUILD_DIR/obj" -name '*.class')
"$D8" --min-api 26 --lib "$PLATFORM_JAR" --output "$BUILD_DIR/dex" "${CLASS_FILES[@]}"

echo "==> Packaging classes.dex and lib/arm64-v8a/libupaaod.so"
cp "$BUILD_DIR/dex/classes.dex" "$BUILD_DIR/apk_stage/classes.dex"
(
    cd "$BUILD_DIR/apk_stage"
    zip -q -u "$BUILD_DIR/unaligned.apk" classes.dex
    zip -q -0 -u "$BUILD_DIR/unaligned.apk" lib/arm64-v8a/libupaaod.so
)

echo "==> Aligning APK"
ZIPALIGN_HELP="$("$ZIPALIGN" 2>&1 || true)"
if printf '%s\n' "$ZIPALIGN_HELP" | grep -q -- '-P'; then
    "$ZIPALIGN" -P 16 -f 4 "$BUILD_DIR/unaligned.apk" "$BUILD_DIR/aligned.apk"
else
    echo "WARNING: zipalign does not support -P 16 (upgrade Android build-tools >= 35.0.0 for 16 KB APK alignment); falling back to -p -f 4" >&2
    "$ZIPALIGN" -p -f 4 "$BUILD_DIR/unaligned.apk" "$BUILD_DIR/aligned.apk"
fi

if [ "$RELEASE_MODE" -eq 1 ]; then
    echo "==> Signing release APK (alias: $UPAAOD_KEY_ALIAS)"
    export UPAAOD_KEYSTORE_PASS UPAAOD_KEY_PASS
    "$APKSIGNER" sign \
        --ks "$UPAAOD_KEYSTORE" \
        --ks-key-alias "$UPAAOD_KEY_ALIAS" \
        --ks-pass env:UPAAOD_KEYSTORE_PASS \
        --key-pass env:UPAAOD_KEY_PASS \
        --out "$APK_OUT" \
        "$BUILD_DIR/aligned.apk"
else
    echo "==> Signing debug APK"
    if [ ! -f "$DEBUG_KEYSTORE" ]; then
        keytool -genkeypair -v \
            -keystore "$DEBUG_KEYSTORE" \
            -storepass android \
            -keypass android \
            -alias upaaod \
            -keyalg RSA \
            -keysize 2048 \
            -validity 10000 \
            -dname "CN=UpaAOD, O=DenialOS, C=US" >/dev/null 2>&1
    fi
    "$APKSIGNER" sign \
        --ks "$DEBUG_KEYSTORE" \
        --ks-key-alias upaaod \
        --ks-pass pass:android \
        --key-pass pass:android \
        --out "$APK_OUT" \
        "$BUILD_DIR/aligned.apk"
fi

"$APKSIGNER" verify --print-certs "$APK_OUT" >/dev/null
ls -lh "$APK_OUT"
echo "APK ready: $APK_OUT"
