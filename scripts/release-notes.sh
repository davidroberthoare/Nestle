#!/bin/sh
# Print the newest section of docs/RELEASE_NOTES.md.
awk '/^## v/{ if (seen) exit; seen=1 } seen { print }' "${1:-docs/RELEASE_NOTES.md}"
