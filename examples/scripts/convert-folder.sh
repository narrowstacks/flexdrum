#!/usr/bin/env bash
# Convert every 3F file under a folder to a 16-bit TIFF and a JPEG, keeping each file's own
# correction. Existing outputs are skipped, so the script can be run again after a failure.
#
#   convert-folder.sh IN_DIR OUT_DIR
set -uo pipefail

FLEXCTL=${FLEXCTL:-flexctl}
in=${1:?usage: convert-folder.sh IN_DIR OUT_DIR}
out=${2:?usage: convert-folder.sh IN_DIR OUT_DIR}
mkdir -p "$out"

ok=0 failed=0 skipped=0
while IFS= read -r -d '' f; do
  base=$(basename "${f%.*}")
  if [[ -e $out/$base.tif ]]; then
    skipped=$((skipped + 1))
    continue
  fi
  if $FLEXCTL convert "$f" --keep-settings \
      --tiff "$out/$base.tif" --bits 16 \
      --export "$out/$base.jpg" --long-edge 1600 --quality 88 2>"$out/$base.log"; then
    rm -f "$out/$base.log"
    ok=$((ok + 1))
  else
    echo "failed: $f (see $out/$base.log)" >&2
    failed=$((failed + 1))
  fi
done < <(find "$in" -type f -name '*.fff' -print0 | sort -z)

echo "converted $ok, skipped $skipped, failed $failed"
[[ $failed -eq 0 ]]
