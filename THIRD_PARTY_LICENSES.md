# Third-Party Licenses

## DejaVu Fonts (`crates/prism-gfx/assets/DejaVuSans*.ttf`)

Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved.
Copyright (c) 2006 by Tavmjong Bah. All Rights Reserved.

Permission is hereby granted, free of charge, to any person obtaining a copy of
the fonts accompanying this license ("Fonts") and associated documentation files
(the "Font Software"), to reproduce and distribute the modifications to the
Bitstream Vera Font Software, including without limitation the rights to use,
copy, modify, merge, publish, distribute, and/or sell copies of the Font
Software, and to permit persons to whom the Font Software is furnished to do so,
subject to the following conditions:

The above copyright and trademark notices and this permission notice shall be
included in all copies of one or more of the Font Software typefaces.

THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM OTHER DEALINGS IN THE
FONT SOFTWARE.

## Rust & Lua Dependencies

PrismOS bundles Lua 5.4 (MIT License) via `mlua` (`vendored` feature) and
pure-Rust crates under MIT/Apache-2.0/BSD/ISC/MPL-2.0 licenses.

## Proprietary Hardware Blobs (Not Distributed)

Google Glass Explorer Edition XE24 factory firmware images (Linux 3.4.94
`zImage` and BCM4330 Wi-Fi firmware) are NOT included in this repository.
Users obtain them locally via `scripts/fetch.sh` with pinned provenance hashes
or supply their own local copy via `--xe24-zip`.
