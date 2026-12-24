#!/usr/bin/env bash
# The Vita build plays the whole game by itself in Vita3K; tools/soak.py says how.
#
#   soak.sh [--jobs N] [--seconds S] [--labels FILE] | soak.sh again NAME | soak.sh status
set -euo pipefail
exec python3 "$(dirname "$(realpath "$0")")/soak.py" "$@"
