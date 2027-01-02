#!/bin/sh
# Checks, tests and packs the Stream Deck plugin (integrations/streamdeck) into
# dist/org.flexdrum.streamdeck.streamDeckPlugin. Needs Node 22.18 or later.
set -eu
cd "$(dirname "$0")/../integrations/streamdeck"
mkdir -p ../../dist
npm ci --no-fund --no-audit
npm run check
npm run build
npm test
npm run validate
npm run pack
