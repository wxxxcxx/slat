#!/usr/bin/env bash
# PROTOTYPE launcher — throwaway. Bar icon hover/click feedback options.
# Keys: 1-6 hover style · Q/W/E/R press style · click icons to feel it
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
url="file://${here}/index.html"
echo "PROTOTYPE → ${url}"
open "${url}"
