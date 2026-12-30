#!/bin/sh
# Asks Linux to search the parallel SCSI buses again, for a scanner that was turned on after the
# computer. The .deb and packaging/linux/scanner-access.sh install it as
# /usr/lib/flexdrum/rescan-scsi, which the person at the computer may run as root through pkexec
# without a password (org.flexdrum.rescan-scsi.policy). So it must take no input: no arguments, no
# environment, no files that a user can write.
# Where it is not installed, the same text runs after the person typed a password
# (linux_rescan.rs, which has the same choice of adapters).
for host in /sys/class/scsi_host/host*; do
    [ -e "$host/scan" ] || continue
    class=
    if [ -r "$host/device/../class" ]; then read -r class < "$host/device/../class"; fi
    case "$class" in
        0x0100*) ;;
        *) [ -e "/sys/class/spi_host/${host##*/}" ] || continue ;;
    esac
    echo "- - -" > "$host/scan"
done
exit 0
