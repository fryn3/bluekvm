#!/usr/bin/env python3
"""Encode the test page as a data URL for the type step in TestGestures.kt.
Safari can open this page without a network route to the laptop."""
import pathlib
import re
import urllib.parse

page = pathlib.Path(__file__).with_name("index.html").read_text(encoding="utf-8").replace("\n", "")
# Keep the URL short. Escape script separators, anchors, spaces, percent signs
# and shell quotes. Lowercase hex digits need fewer Shift presses.
url = re.sub(r"%[0-9A-F]{2}", lambda m: m.group().lower(), urllib.parse.quote(page, safe="""()*!=+,/:?@$<>{}[]"|^&-_.~"""))
assert "'" not in url
print("data:text/html," + url)
