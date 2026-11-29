The fonts TheTaaJ carries (K43, K117; journal entry 228): subsets of
DejaVu Sans Mono and DejaVu Sans, from Ubuntu's fonts-dejavu-core
(/usr/share/fonts/truetype/dejavu), with their licence beside them
(LICENSE-DejaVu.txt).

They are built into the terminal, which is built into the kernel's
image: whole, the two fonts are 1.1 MB, and pushed the image past what
the UEFI loader can place below the firmware's memory (and off the 4 MB
EFI boot image). So they keep only the characters TheTaaJ draws with
them, and no hinting (TheTaaJ's rasteriser does not use it); their name
table, with the copyright and licence notices, is kept. Made with
fontTools' pyftsubset (fonttools 4, from PyPI):

  pyftsubset DejaVuSansMono.ttf --unicodes="U+0020-007E,U+00A0-052F,U+0530-058F,U+0600-06FF,U+10A0-10FF,U+1E00-1FFF,U+2000-27BF,U+FFFD" \
      --no-hinting --layout-features='' --name-IDs='*' --name-languages='*' \
      --output-file=DejaVuSansMono.ttf
  pyftsubset DejaVuSans.ttf --unicodes="U+0590-05FF,U+0600-06FF,U+0750-077F,U+FB1D-FB4F" \
      --no-hinting --layout-features='' --name-IDs='*' --name-languages='*' \
      --output-file=DejaVuSans.ttf

DejaVu Sans Mono: Latin (with its extensions), Greek, Cyrillic, Armenian,
Georgian, Arabic, punctuation, currency, letterlike symbols, arrows,
mathematics, technical symbols, box drawing, blocks, shapes, dingbats.
DejaVu Sans: what the first has not of those scripts - Hebrew, more
Arabic. To add characters: run the commands again with more ranges, on
the original fonts.
