#!/usr/bin/env bash
# PROTOTYPE launcher — throwaway. Opens the bar-interaction mock in the browser.
#
#   ./run.sh                 T(今天,对照)
#   ./run.sh P               P(发丝轨 + 悬停展开)
#   ./run.sh R notched       2nd arg: notched|plain
#
# Params: variant=T|R|B|P|C|F · screen=notched|plain · dock=1 · guides=0
# Keys:   ←/→ variant · space 折叠/展开 · n 刘海/普通 · d Dock · g 标注 · esc 收起
#         C 方案:按住 ⌥(左 Alt)在光标处弹出胶囊
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
variant="${1:-T}"
screen="${2:-notched}"

query="variant=${variant}&screen=${screen}"
url="file://${here}/index.html?${query}"
echo "PROTOTYPE → ${url}"
open "${url}"
