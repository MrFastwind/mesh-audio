#!/usr/bin/env python3
import sys
from pathlib import Path

src = Path(sys.argv[1]).read_bytes()
dst = Path(sys.argv[2])
with dst.open("w", encoding="utf-8") as f:
    f.write("/* generated from %s; do not edit */\n" % sys.argv[1])
    f.write("static const unsigned char ui_html_bytes[] = {\n")
    for i in range(0, len(src), 16):
        chunk = src[i:i + 16]
        f.write("  " + ",".join("0x%02x" % b for b in chunk) + ",\n")
    f.write("  0x00\n};\n")
    f.write("static const unsigned int ui_html_len = %d;\n" % len(src))
