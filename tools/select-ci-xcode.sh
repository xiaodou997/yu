#!/bin/sh
# GitHub Actions: select once, before Metal setup or any Swift/Rust build.
set -eu

matches_pin() {
    [ -d "$1" ] &&
        version=$(DEVELOPER_DIR="$1" xcodebuild -version 2>/dev/null) &&
        printf '%s\n' "$version" | grep -qx 'Build version 27A266a' &&
        [ "$(DEVELOPER_DIR="$1" xcrun --sdk macosx --show-sdk-version)" = 27.0 ]
}

if [ -n "${DEVELOPER_DIR:-}" ]; then
    if ! matches_pin "$DEVELOPER_DIR"; then
        echo "Explicit DEVELOPER_DIR does not provide Xcode build 27A266a and macOS SDK 27.0." >&2
        exit 1
    fi
    selected=$DEVELOPER_DIR
else
    selected=''
    for candidate in "$(xcode-select -p)" /Applications/Xcode_27.app/Contents/Developer /Applications/Xcode*.app/Contents/Developer; do
        if matches_pin "$candidate"; then
            selected=$candidate
            break
        fi
    done
    if [ -z "$selected" ]; then
        echo 'No Xcode build 27A266a with macOS SDK 27.0 found. Install the pinned Xcode or set DEVELOPER_DIR on the custom runner.' >&2
        exit 1
    fi
fi

printf 'DEVELOPER_DIR=%s\n' "$selected" >> "${GITHUB_ENV:?GitHub Actions environment file is required}"
DEVELOPER_DIR="$selected" xcodebuild -version
DEVELOPER_DIR="$selected" xcrun --sdk macosx --show-sdk-version
