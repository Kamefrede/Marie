#!/usr/bin/env bash
# Plays the whole game by itself in Vita3K.
#
#   soak.sh [--jobs N] [--seconds S] [--labels FILE] | soak.sh again NAME | soak.sh status
set -euo pipefail
exec python3 "$(dirname "$(realpath "$0")")/soak.py" "$@"
