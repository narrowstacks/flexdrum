#!/bin/sh
# Lets the person at a Linux computer use a Flextight without root or a password. The .deb installs
# the same files; run this once for the AppImage, Homebrew, or flexctl on its own:
#
#   curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh | sudo sh
#
# It installs
#   /etc/udev/rules.d/60-flexdrum.rules                             use of the scanner
#   /usr/lib/flexdrum/rescan-scsi                                   the search for a SCSI scanner
#   /usr/share/polkit-1/actions/org.flexdrum.rescan-scsi.policy     that was turned on late
# from the main branch, or from the tag given as an argument (sh -s -- v0.2.0). To undo it, delete
# them. Where /usr is read-only it installs only the first, and the search asks for a password.
set -eu

fail() {
    echo "scanner access: $*" >&2
    exit 1
}

# In a function, so that a download that breaks off runs nothing.
main() {
    [ "$(id -u)" = 0 ] || fail "needs root: run it with sudo"
    base=${FLEXDRUM_ACCESS_URL:-https://raw.githubusercontent.com/narrowstacks/flexdrum/${1:-main}}
    helper=/usr/lib/flexdrum/rescan-scsi
    policy=/usr/share/polkit-1/actions/org.flexdrum.rescan-scsi.policy

    # Everything is here before anything is installed.
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    for file in packaging/linux/60-flexdrum.rules packaging/linux/org.flexdrum.rescan-scsi.policy \
        crates/flextight-transport/src/rescan-scsi.sh; do
        curl -fsSL "$base/$file" -o "$tmp/${file##*/}" || fail "could not download $base/$file"
    done

    install -Dm644 "$tmp/60-flexdrum.rules" /etc/udev/rules.d/60-flexdrum.rules ||
        fail "could not install the udev rule"
    udevadm control --reload && udevadm trigger --subsystem-match=scsi_generic ||
        echo "Restart the computer to start the udev rule."

    # The helper last: where it exists, Flexdrum expects the policy and asks for no password.
    if install -Dm644 "$tmp/org.flexdrum.rescan-scsi.policy" "$policy" 2>/dev/null &&
        install -Dm755 "$tmp/rescan-scsi.sh" "$helper" 2>/dev/null; then
        echo "Flexdrum can now use the scanner, and find a SCSI scanner without a password."
    else
        # Not half of it, also from an earlier run.
        rm -f "$helper" "$policy" 2>/dev/null || true
        echo "Flexdrum can now use the scanner. This script could not write to /usr, so the search for a"
        echo "SCSI scanner that was turned on after the computer still asks for a password."
    fi
}

main "$@"
