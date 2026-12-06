#!/usr/bin/env bash
set -euo pipefail
# pgrep/pkill fail under some locales (C.UTF-8), which left the old app running.
export LC_ALL=C

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# SCRAWL_APP_DIR builds the signed bundle somewhere else (staging for remote installs, see
# install-app-remote.sh); SCRAWL_NO_LAUNCH=1 skips the ~/bin link and the restart.
APP_DIR="${SCRAWL_APP_DIR:-${HOME}/Applications/Scrawl.app}"
CONTENTS_DIR="${APP_DIR}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"
FRAMEWORKS_DIR="${CONTENTS_DIR}/Frameworks"
SIGN_ID="Developer ID Application: Christopher Langton (QC99C9JE59)"
# The app itself (started bare, or as `scrawl app …`), installed or run from a checkout: never a
# `scrawl record` or `scrawl export` another session runs from the same binary, nor its helpers.
APP_PROCESS='(Scrawl\.app/Contents/MacOS|target/debug)/scrawl( app( .*)?)?$'
SPARKLE_PUBLIC_KEY="mIek27lttJe8cIBqVZFhh6reRKjpTx1h9ZY9OKWPtuM="

# Never replace or restart Scrawl in the middle of a capture: the narration lives in memory until
# the recording stops, so a restart loses it (and copying over a running binary can crash it).
# Every Scrawl lists what it records and builds (`scrawl live`): the app's own capture, an iPhone
# it is showing, and each `scrawl record` another session runs. An app from before that list is
# caught by its video: a bundle with no scrawl.json whose video changed in the last 20 s.
# Checked now, again once the build is done (it takes minutes, and a recording can start in
# them) and once more before the restart. SCRAWL_INSTALL_ANYWAY=1 skips the checks.
live_recordings() {
  local bin listed
  for bin in "${REPO_DIR}/target/debug/scrawl" "${MACOS_DIR}/scrawl"; do
    [[ -x "${bin}" ]] || continue
    # A binary from before `scrawl live` fails here: ask the next.
    if listed="$("${bin}" live 2>/dev/null)"; then
      printf '%s' "${listed}"
      return 0
    fi
  done
}
refuse_while_recording() {
  [[ -z "${SCRAWL_INSTALL_ANYWAY:-}" && -z "${SCRAWL_NO_LAUNCH:-}" ]] || return 0
  local busy
  busy="$(live_recordings)"
  if [[ -z "${busy}" ]]; then
    busy="$(recording_bundle)" || return 0
  fi
  echo "Scrawl is recording; ${1}. Run this again once it's done." >&2
  echo "${busy}" >&2
  exit 75
}
recording_bundle() {
  local captures="${SCRAWL_CAPTURES_DIR:-}"
  if [[ -z "${captures}" && -f "${HOME}/.config/scrawl/config.json" ]]; then
    captures="$(plutil -extract capturesDir raw -o - "${HOME}/.config/scrawl/config.json" 2>/dev/null || true)"
  fi
  captures="${captures:-${HOME}/Library/Application Support/scrawl/captures}"
  [[ -d "${captures}" ]] || return 1
  local video
  while IFS= read -r video; do
    if [[ ! -f "$(dirname "${video}")/scrawl.json" ]]; then
      dirname "${video}"
      return 0
    fi
  done < <(find "${captures}" -maxdepth 2 \( -name recording.mp4 -o -name recording.mov \) -mtime -20s 2>/dev/null)
  return 1
}
refuse_while_recording "not installing over it"

# Every other Scrawl.app on this Mac: the same identifier in the other Applications folder (an older
# install, a release dragged from its disk image). See retire_other_copies.
same_dir() {
  [[ -d "${1}" && -d "${2}" && "$(cd "${1}" && pwd -P)" == "$(cd "${2}" && pwd -P)" ]]
}
other_copies() {
  local copy
  for copy in "/Applications/Scrawl.app" "${HOME}/Applications/Scrawl.app"; do
    [[ -d "${copy}" ]] && ! same_dir "${copy}" "${APP_DIR}" || continue
    [[ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "${copy}/Contents/Info.plist" 2>/dev/null)" == "dev.kitlangton.scrawl" ]] || continue
    printf '%s\n' "${copy}"
  done
}

cd "${REPO_DIR}"
chmod +x "${REPO_DIR}/scripts/setup-sparkle.sh" "${REPO_DIR}/scripts/release-app.sh" 2>/dev/null || true
SPARKLE_DIR="$("${REPO_DIR}/scripts/setup-sparkle.sh" 2>/dev/null || true)"
taskpolicy -c utility cargo build -j 3

# The certificate macOS holds Scrawl's grants under, read before the new binaries replace it: the
# running copy's first (the person gave its grants last: 2026-12-07 they were the /Applications
# copy's, not this folder's), then this folder's, then the other copy's. Only one still valid here.
VALID_IDS="$(security find-identity -v -p codesigning 2>/dev/null || true)"
running_copy() {
  local pid exe
  for pid in $(pgrep -f "${APP_PROCESS}" || true); do
    exe="$(ps -o comm= -p "${pid}" 2>/dev/null || true)"
    if [[ "${exe}" == *.app/Contents/MacOS/scrawl ]]; then
      printf '%s\n' "${exe%/Contents/MacOS/scrawl}"
      return 0
    fi
  done
}
PREV_ID=""
CERTS="$(mktemp -d)"
while IFS= read -r copy; do
  rm -f "${CERTS}"/cert*
  [[ -n "${copy}" ]] && codesign -d --extract-certificates="${CERTS}/cert" "${copy}" 2>/dev/null && [[ -f "${CERTS}/cert0" ]] || continue
  cert_hash="$(shasum -a 1 "${CERTS}/cert0" | awk '{ print toupper($1) }')"
  if grep -q "${cert_hash}" <<<"${VALID_IDS}"; then
    PREV_ID="${cert_hash}"
    break
  fi
done < <(running_copy; printf '%s\n' "${APP_DIR}"; other_copies)
rm -rf "${CERTS}"

refuse_while_recording "built, not installed over it"

mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}" "${FRAMEWORKS_DIR}" "${HOME}/bin"

rm -f "${MACOS_DIR}/scrawl" "${MACOS_DIR}/scrawl-helper"
cp -f "${REPO_DIR}/target/debug/scrawl" "${MACOS_DIR}/scrawl"
cp -f "${REPO_DIR}/target/debug/scrawl-helper" "${MACOS_DIR}/scrawl-helper"
chmod +x "${MACOS_DIR}/scrawl" "${MACOS_DIR}/scrawl-helper"

if [[ -f "${REPO_DIR}/assets/Scrawl.icns" ]]; then
  cp -f "${REPO_DIR}/assets/Scrawl.icns" "${RESOURCES_DIR}/Scrawl.icns"
fi

if [[ -n "${SPARKLE_DIR}" && -d "${SPARKLE_DIR}/Sparkle.framework" ]]; then
  rm -rf "${FRAMEWORKS_DIR}/Sparkle.framework"
  /usr/bin/ditto "${SPARKLE_DIR}/Sparkle.framework" "${FRAMEWORKS_DIR}/Sparkle.framework"
fi

cat > "${CONTENTS_DIR}/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>scrawl</string>
  <key>CFBundleIconFile</key>
  <string>Scrawl</string>
  <key>CFBundleIdentifier</key>
  <string>dev.kitlangton.scrawl</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Scrawl</string>
  <key>CFBundleDisplayName</key>
  <string>Scrawl</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSMinimumSystemVersion</key>
  <string>15.0</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSScreenCaptureUsageDescription</key>
  <string>Scrawl captures your screen to build annotated agent bundles.</string>
  <key>NSBluetoothAlwaysUsageDescription</key>
  <string>Scrawl brings your AirPods back to this Mac when another device takes them during a recording.</string>
  <key>NSMicrophoneUsageDescription</key>
  <string>Scrawl records your voice to align transcripts with keyframes.</string>
  <key>NSCameraUsageDescription</key>
  <string>Scrawl mirrors and records a cabled iPhone's screen.</string>
  <key>NSSpeechRecognitionUsageDescription</key>
  <string>Scrawl transcribes your narration on this Mac.</string>
  <key>NSAppleEventsUsageDescription</key>
  <string>Scrawl reads the address of the browser tab you captured, to send a capture of a dev site to its project's session.</string>
  <key>SUEnableAutomaticChecks</key>
  <false/>
  <key>SUAutomaticallyUpdate</key>
  <false/>
  <key>SUAllowsAutomaticUpdates</key>
  <false/>
  <key>SUFeedURL</key>
  <string>https://scrawl.kitlangton.com/appcast.xml</string>
  <key>SUPublicEDKey</key>
  <string>${SPARKLE_PUBLIC_KEY}</string>
  <key>SUVerifyUpdateBeforeExtraction</key>
  <true/>
</dict>
</plist>
PLIST

# SCRAWL_SIGN_ID, else Kit's Developer ID, else the certificate that signed the installed app (a new
# one in the keychain would cost its grants), else your own Apple Development certificate (by hash:
# an expired one can share its name), else ad hoc. A certificate keeps Screen Recording, Microphone
# and Accessibility across rebuilds; an ad-hoc signature is new every build, so macOS asks again.
# The first build signed with a certificate may show a keychain prompt: Always Allow.
if [[ -n "${SCRAWL_SIGN_ID:-}" ]]; then
  IDENTITY="${SCRAWL_SIGN_ID}"
elif grep -q "${SIGN_ID}" <<<"${VALID_IDS}"; then
  IDENTITY="${SIGN_ID}"
elif [[ -n "${PREV_ID}" ]]; then
  IDENTITY="${PREV_ID}"
else
  IDENTITY="$(awk '/"Apple Development: /{ print $2; exit }' <<<"${VALID_IDS}")"
  IDENTITY="${IDENTITY:--}"
fi
if [[ "${IDENTITY}" == "-" ]]; then
  echo "Signing ad hoc: macOS will ask for its permissions again after each install" >&2
else
  echo "Signing with $(grep -m1 -F "${IDENTITY}" <<<"${VALID_IDS}" | sed 's/^ *[0-9]*) //' || echo "${IDENTITY}")" >&2
fi
# The requirement macOS files each grant under: this identifier from this team, not this one
# certificate. codesign's default names the certificate, so a renewed one (yearly, for Apple
# Development) or a teammate's cost Screen Recording, the Microphone, the Camera and Accessibility;
# under the team they stay. A grant made under the old requirement still holds: this certificate
# meets it.
TEAM=""
if [[ "${IDENTITY}" != "-" ]]; then
  PROBE_DIR="$(mktemp -d)"
  cp /usr/bin/true "${PROBE_DIR}/probe"
  if codesign --force --sign "${IDENTITY}" "${PROBE_DIR}/probe" 2>/dev/null; then
    TEAM="$(codesign -dv "${PROBE_DIR}/probe" 2>&1 | sed -n 's/^TeamIdentifier=//p')"
  fi
  rm -rf "${PROBE_DIR}"
  [[ "${TEAM}" =~ ^[A-Z0-9]{10}$ ]] || TEAM=""
fi
sign() {
  local identifier="${1}" path="${2}"
  if [[ -n "${TEAM}" ]]; then
    codesign --force --sign "${IDENTITY}" --identifier "${identifier}" \
      --requirements "=designated => identifier \"${identifier}\" and anchor apple generic and certificate leaf[subject.OU] = \"${TEAM}\"" \
      "${path}"
  else
    codesign --force --sign "${IDENTITY}" --identifier "${identifier}" "${path}"
  fi
}
if [[ -d "${FRAMEWORKS_DIR}/Sparkle.framework/Versions/B" ]]; then
  SPARKLE_VER="${FRAMEWORKS_DIR}/Sparkle.framework/Versions/B"
  codesign --force --sign "${IDENTITY}" "${SPARKLE_VER}/XPCServices/Installer.xpc"
  codesign --force --sign "${IDENTITY}" --preserve-metadata=entitlements "${SPARKLE_VER}/XPCServices/Downloader.xpc"
  codesign --force --sign "${IDENTITY}" "${SPARKLE_VER}/Autoupdate"
  codesign --force --sign "${IDENTITY}" "${SPARKLE_VER}/Updater.app"
  codesign --force --sign "${IDENTITY}" "${FRAMEWORKS_DIR}/Sparkle.framework"
fi
sign "dev.kitlangton.scrawl.helper" "${MACOS_DIR}/scrawl-helper"
sign "dev.kitlangton.scrawl" "${APP_DIR}"

# Scrawl Studio, an app of its own beside Scrawl: a Dock icon, a desk to drop things on, files
# opened with it. The same two binaries, the helper as its main executable: started bare under this
# identifier it opens the desk (helper/StudioApp.swift), and the `scrawl` beside it composes and
# renders (`scrawl film`). Copies, not links: each bundle seals its own. Built beside the installed
# Scrawl; a staged build (SCRAWL_APP_DIR) makes one only where SCRAWL_STUDIO_DIR says.
STUDIO_DIR="${SCRAWL_STUDIO_DIR:-}"
if [[ -z "${STUDIO_DIR}" && -z "${SCRAWL_APP_DIR:-}" ]]; then
  STUDIO_DIR="${HOME}/Applications/Scrawl Studio.app"
fi
if [[ -n "${STUDIO_DIR}" ]]; then
  STUDIO_MACOS="${STUDIO_DIR}/Contents/MacOS"
  mkdir -p "${STUDIO_MACOS}" "${STUDIO_DIR}/Contents/Resources"
  # A new file, not one written over: a Studio that is open keeps running the old one.
  rm -f "${STUDIO_MACOS}/scrawl" "${STUDIO_MACOS}/scrawl-helper"
  cp -f "${REPO_DIR}/target/debug/scrawl" "${STUDIO_MACOS}/scrawl"
  cp -f "${REPO_DIR}/target/debug/scrawl-helper" "${STUDIO_MACOS}/scrawl-helper"
  chmod +x "${STUDIO_MACOS}/scrawl" "${STUDIO_MACOS}/scrawl-helper"
  cp -f "${REPO_DIR}/assets/Studio.icns" "${STUDIO_DIR}/Contents/Resources/Studio.icns"
  cat > "${STUDIO_DIR}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>scrawl-helper</string>
  <key>CFBundleIconFile</key>
  <string>Studio</string>
  <key>CFBundleIdentifier</key>
  <string>dev.kitlangton.scrawl.studio</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Scrawl Studio</string>
  <key>CFBundleDisplayName</key>
  <string>Scrawl Studio</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSMinimumSystemVersion</key>
  <string>15.0</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.video</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Film material</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.movie</string>
        <string>public.image</string>
        <string>public.audio</string>
        <string>public.plain-text</string>
        <string>net.daringfireball.markdown</string>
        <string>public.folder</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
PLIST
  sign "dev.kitlangton.scrawl.studio.tool" "${STUDIO_MACOS}/scrawl"
  sign "dev.kitlangton.scrawl.studio" "${STUDIO_DIR}"
  # Known to Launch Services at once: Spotlight, `open -a "Scrawl Studio"`, Open With.
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "${STUDIO_DIR}" || true
fi

if [[ "${SCRAWL_NO_LAUNCH:-0}" == "1" ]]; then
  exit 0
fi

ln -sf "${MACOS_DIR}/scrawl" "${HOME}/bin/scrawl"


scrawl_running() {
  local status=0
  pgrep -f "${APP_PROCESS}" >/dev/null || status=$?
  case "${status}" in
    0) return 0 ;;
    1) return 1 ;;
    *) echo "pgrep failed (exit ${status}); can't tell whether the old Scrawl stopped" >&2; exit 1 ;;
  esac
}

refuse_while_recording "installed, not restarted"

# The app and the helpers it started (its Settings window, its microphones).
for pid in $(pgrep -f "${APP_PROCESS}" || true); do
  helpers="$(pgrep -P "${pid}" || true)"
  kill "${pid}" 2>/dev/null || true
  for helper in ${helpers}; do
    kill "${helper}" 2>/dev/null || true
  done
done
for _ in {1..40}; do
  scrawl_running || break
  sleep 0.05
done
if scrawl_running; then
  pgrep -fl "${APP_PROCESS}" >&2 || true
  echo "the old Scrawl is still running; quit it and run this again" >&2
  exit 1
fi
# One Scrawl.app on this Mac. Another copy under the same identifier, signed by another certificate,
# takes turns with this one at macOS's grants: each start of one finds the other's requirement on
# them, and macOS asks again (2026-12-07: a login item started an older /Applications copy, and
# tccd failed to match it for Screen Recording, the Microphone, the Camera and Accessibility; it
# also had no `scrawl film`, and Homebrew's `scrawl` link ran it). Stopped above with this one, it
# goes to the Trash, and its login item and `scrawl` links come here.
retire_other_copies() {
  local copy link items
  while IFS= read -r copy; do
    [[ -n "${copy}" ]] || continue
    for link in /opt/homebrew/bin/scrawl /usr/local/bin/scrawl; do
      if [[ -L "${link}" && "$(readlink "${link}")" == "${copy}"/* ]]; then
        ln -sf "${MACOS_DIR}/scrawl" "${link}" || true
      fi
    done
    items="$(osascript -e 'tell application "System Events" to get the path of every login item' 2>/dev/null || true)"
    if [[ ", ${items}, " == *", ${copy}, "* ]]; then
      osascript - "${copy}" "${APP_DIR}" >/dev/null <<'APPLESCRIPT' ||
on run argv
  tell application "System Events"
    delete (every login item whose path is (item 1 of argv))
    if (count of (every login item whose path is (item 2 of argv))) is 0 then
      make login item at end with properties {path:(item 2 of argv), hidden:false}
    end if
  end tell
end run
APPLESCRIPT
        echo "Couldn't move the login item from ${copy}: change it in System Settings › General › Login Items" >&2
    fi
    if /usr/bin/trash "${copy}" 2>/dev/null || mv "${copy}" "${HOME}/.Trash/Scrawl $(date '+%Y-%m-%d %H.%M.%S').app" 2>/dev/null; then
      echo "Moved the other Scrawl (${copy}) to the Trash: two copies take turns at its permissions" >&2
    else
      echo "Couldn't move ${copy} to the Trash: drag it there, or macOS keeps asking for Scrawl's permissions" >&2
    fi
  done < <(other_copies)
}
retire_other_copies

open -a "${APP_DIR}" || (sleep 0.3 && open -n -a "${APP_DIR}")
sleep 0.3
pgrep -fl "${APP_PROCESS}"
