#!/bin/sh
# Downloads the pinned Sparkle release into target/release-deps and prints its folder (its bin/
# has sign_update and generate_keys).
set -eu
. "$(dirname "$0")/common.sh" 2>/dev/null
get_sparkle
