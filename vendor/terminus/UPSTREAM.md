# Terminus bitmap font

The original `ter-u16n.bdf` and `OFL.TXT` are from
[Terminus Font 4.49.1](https://terminus-font.sourceforge.net/), mirrored at
[this commit](https://github.com/mikebeaton/terminus-font-4.49.1/tree/8a2dd49b9a93d0b0a2c192c7961829ae3394a8d6).
Copyright 2020 Dimitar Toshkov Zhekov. The font is distributed under the
SIL Open Font License 1.1.

`scripts/make-font.py` converts the BDF glyphs to the desktop's 256-cell CP437
bitmap. The generated file is named `font8x16.bin`.
