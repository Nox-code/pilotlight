#!/usr/bin/env bash
# Prints Markdown release notes for a tag: the commits since the previous tag, then how to install.
# Usage: .github/scripts/release-notes.sh v0.37.0 [owner/repo]
# The Release workflow uses it for the draft. Edit the draft on GitHub before publishing if a change
# needs more explanation than its commit title.
set -euo pipefail

tag=$1
repo=${2:-Nox-code/pilotlight}
version=${tag#v}
prev=$(git describe --tags --abbrev=0 "$tag^" 2>/dev/null || true)

echo "## What's changed"
echo
# Commit titles, oldest first, minus Dependabot and merge noise and the "(0.37.0)" version suffix.
git log --no-merges --reverse --format='%s' "${prev:+$prev..}$tag" \
  | { grep -vE '^(Bump |Merge )' || true; } \
  | sed -E 's/ \([0-9]+\.[0-9]+\.[0-9]+\)//; s/^/- /'
echo
if [ -n "$prev" ]; then
  echo "Every change: [$prev...$tag](https://github.com/$repo/compare/$prev...$tag)"
  echo
fi

cat <<EOF
## Install

**Already on Pilotlight 0.38.0 or later?** Pilotlight offers this update itself: choose **Install and restart** in the banner, or **Settings → Updates → Check for updates**.

Otherwise:

1. Download **\`Pilotlight_${version}_x64-setup.exe\`** below and run it. It installs for your user only, without administrator rights.
2. The installer isn't code-signed yet, so Windows SmartScreen may say it "protected your PC". Choose **More info**, then **Run anyway**.
3. New to Pilotlight? Follow [Getting started](https://github.com/$repo/blob/$tag/docs/getting-started.md).

Pilotlight needs Windows 10 or 11, 64-bit.
EOF
