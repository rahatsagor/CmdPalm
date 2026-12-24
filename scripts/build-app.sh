#!/bin/bash
# Builds a release copy of CmdPalm.app into build/Release/.
#
#   scripts/build-app.sh [--version 1.2.3] [--debug]
#
# Environment:
#   CMDPALM_SIGN_IDENTITY  Code signing identity name. Defaults to
#                          "CmdPalm Self-Signed" when that identity exists
#                          (see scripts/make-signing-identity.sh), otherwise
#                          ad-hoc ("-").
#   CMDPALM_KEYCHAIN       Keychain holding the identity (optional).
#   CMDPALM_UPDATE_KEY     Sparkle EdDSA public key. Without it the build
#                          never checks for updates.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
CONFIGURATION=Release
VERSION=""
CI_PREPARED=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      [[ $# -ge 2 ]] || { echo "error: --version needs a value, like 1.2.3" >&2; exit 2; }
      VERSION="${2#v}"; shift 2 ;;
    --ci-prepared) CI_PREPARED=1; shift ;;
    --debug) CONFIGURATION=Debug; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

# Only the unsigned CI smoke build can reuse this job’s prepared inputs.
# The versioned signing job must always build from the checkout.
if [[ "$CI_PREPARED" == 1 ]]; then
  if [[ "${GITHUB_ACTIONS:-}" != true || -n "$VERSION" || -n "${CMDPALM_SIGN_IDENTITY:-}" || -n "${CMDPALM_KEYCHAIN:-}" || -n "${CMDPALM_UPDATE_KEY:-}" ]]; then
    echo "error: --ci-prepared requires an unversioned, ad-hoc GitHub Actions build" >&2
    exit 2
  fi
  export CMDPALM_SIGN_IDENTITY=-
fi

if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
fi
if [[ ! "$VERSION" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]?)\.(0|[1-9][0-9]?)$ ]]; then
  echo "error: use a version like 1.2.3 with minor and patch numbers below 100 (got '$VERSION')" >&2
  exit 2
fi
# Sparkle compares build numbers, so derive one that always increases.
BUILD=$(( BASH_REMATCH[1] * 10000 + BASH_REMATCH[2] * 100 + BASH_REMATCH[3] ))

export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
for tool in cargo bun xcodegen xcodebuild; do
  command -v "$tool" >/dev/null || { echo "error: $tool is required (see CONTRIBUTING.md)" >&2; exit 1; }
done

echo "==> Building CmdPalm $VERSION ($BUILD), $CONFIGURATION"
if [[ "$CI_PREPARED" == 1 ]]; then
  "$ROOT/scripts/build-core.sh" --check
  for file in web/dist/index.html apple/CmdPalm.xcodeproj/project.pbxproj; do
    if [[ ! -s "$ROOT/$file" ]]; then
      echo "error: missing prepared input $file" >&2
      exit 1
    fi
  done
else
  "$ROOT/scripts/build-core.sh"
  (cd "$ROOT/web" && bun install --frozen-lockfile && bun run build)
  (cd "$ROOT/apple" && xcodegen generate --quiet)
fi

DERIVED="$ROOT/build/DerivedData"
LOG="$ROOT/build/xcodebuild.log"
mkdir -p "$ROOT/build"
if ! CMDPALM_SKIP_WEB=1 CMDPALM_PREPARED_CORE=1 xcodebuild \
  -project "$ROOT/apple/CmdPalm.xcodeproj" \
  -scheme CmdPalm \
  -configuration "$CONFIGURATION" \
  -derivedDataPath "$DERIVED" \
  -destination "platform=macOS,arch=arm64" \
  MARKETING_VERSION="$VERSION" \
  CURRENT_PROJECT_VERSION="$BUILD" \
  CMDPALM_UPDATE_KEY="${CMDPALM_UPDATE_KEY:-}" \
  build >"$LOG" 2>&1; then
  grep -E "error:" "$LOG" | sort -u | head -40 >&2 || true
  echo "error: xcodebuild failed; full log in $LOG" >&2
  exit 1
fi
grep -E "\.swift:[0-9]+:[0-9]+: warning:" "$LOG" | sort -u || true

OUT="$ROOT/build/$CONFIGURATION"
APP="$OUT/CmdPalm.app"
rm -rf "$APP"
mkdir -p "$OUT"
ditto "$DERIVED/Build/Products/$CONFIGURATION/CmdPalm.app" "$APP"

if [[ "$CONFIGURATION" == Release ]]; then
  # -S removes the debug map, which lists every object file by absolute path, but keeps function names so crash logs stay readable.
  strip -S "$APP/Contents/MacOS/CmdPalm"
fi

# A stable signing identity keeps the Accessibility permission across
# updates: macOS ties the permission to the signature, and ad-hoc signatures
# change with every build.
IDENTITY="${CMDPALM_SIGN_IDENTITY:-}"
KEYCHAIN_ARGS=()
if [[ -n "${CMDPALM_KEYCHAIN:-}" ]]; then KEYCHAIN_ARGS=(--keychain "$CMDPALM_KEYCHAIN"); fi
if [[ -z "$IDENTITY" ]]; then
  if security find-identity -p codesigning ${CMDPALM_KEYCHAIN:+"$CMDPALM_KEYCHAIN"} 2>/dev/null | grep -F '"CmdPalm Self-Signed"' >/dev/null; then
    IDENTITY="CmdPalm Self-Signed"
  else
    IDENTITY="-"
    echo "note: signing ad-hoc. Run scripts/make-signing-identity.sh so Accessibility permission survives rebuilds."
  fi
fi

sign() { codesign --force --timestamp=none ${KEYCHAIN_ARGS[@]+"${KEYCHAIN_ARGS[@]}"} --sign "$IDENTITY" "$@"; }
SPARKLE="$APP/Contents/Frameworks/Sparkle.framework/Versions/B"
# Inside-out, as Sparkle's documentation describes for re-signing. The app's
# entitlements turn off library validation: a self-signed identity has no
# Team ID, so the hardened runtime would otherwise refuse Sparkle.framework.
sign --options runtime "$SPARKLE/XPCServices/Installer.xpc"
sign --options runtime --preserve-metadata=entitlements "$SPARKLE/XPCServices/Downloader.xpc"
sign --options runtime "$SPARKLE/Autoupdate"
sign --options runtime "$SPARKLE/Updater.app"
sign --options runtime "$APP/Contents/Frameworks/Sparkle.framework"
sign --options runtime --entitlements "$ROOT/apple/CmdPalm/CmdPalm.entitlements" "$APP"
codesign --verify --deep --strict "$APP"

echo "==> $APP"
echo "    signed with: $IDENTITY"
