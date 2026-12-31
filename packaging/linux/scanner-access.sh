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
#
# With --host (sh -s -- --host) it also sets up a scanner host, whose flexctl serve runs over SSH or
# as a service, where nobody is at the computer. It adds the user who ran sudo, or the one of
# --user NAME, to the group "flexdrum", and installs
#   /etc/udev/rules.d/61-flexdrum-host.rules     use of the scanner and the search, for that group
set -eu

fail() {
    echo "scanner access: $*" >&2
    exit 1
}

# In a function, so that a download that breaks off runs nothing.
main() {
    [ "$(id -u)" = 0 ] || fail "needs root: run it with sudo"
    ref=main host= user=${SUDO_USER:-}
    while [ $# -gt 0 ]; do
        case "$1" in
            --host) host=1 ;;
            --user)
                [ $# -gt 1 ] || fail "--user needs a name"
                host=1 user=$2
                shift
                ;;
            -*) fail "unknown option $1" ;;
            *) ref=$1 ;;
        esac
        shift
    done
    if [ "$host" ]; then
        [ "$user" ] || fail "which user runs flexctl serve? Add --user NAME"
        id -u "$user" >/dev/null 2>&1 || fail "there is no user $user"
    fi
    base=${FLEXDRUM_ACCESS_URL:-https://raw.githubusercontent.com/narrowstacks/flexdrum/$ref}
    helper=/usr/lib/flexdrum/rescan-scsi
    policy=/usr/share/polkit-1/actions/org.flexdrum.rescan-scsi.policy

    # Everything is here before anything is installed.
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    for file in packaging/linux/60-flexdrum.rules packaging/linux/org.flexdrum.rescan-scsi.policy \
        crates/flextight-transport/src/rescan-scsi.sh ${host:+packaging/linux/61-flexdrum-host.rules}; do
        curl -fsSL "$base/$file" -o "$tmp/${file##*/}" || fail "could not download $base/$file"
    done

    install -Dm644 "$tmp/60-flexdrum.rules" /etc/udev/rules.d/60-flexdrum.rules ||
        fail "could not install the udev rule"
    if [ "$host" ]; then
        getent group flexdrum >/dev/null || groupadd --system flexdrum ||
            fail "could not make the group flexdrum"
        usermod -aG flexdrum "$user" || fail "could not add $user to the group flexdrum"
        install -Dm644 "$tmp/61-flexdrum-host.rules" /etc/udev/rules.d/61-flexdrum-host.rules ||
            fail "could not install the udev rule for the scanner host"
    fi
    udevadm control --reload && udevadm trigger --subsystem-match=scsi_generic \
        --subsystem-match=scsi_host --subsystem-match=spi_host ||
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
    if [ "$host" ]; then
        echo "The scanner host is set up for $user, also over SSH and as a service. Restart the computer,"
        echo "then start flexctl serve again as $user."
    fi
}

main "$@"
