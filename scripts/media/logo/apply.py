"""Puts the ball everywhere the app, the site and the Play listing draw it.

    python3 -I scripts/media/logo/apply.py BALL.txt

BALL.txt holds the path data printed by `make_ball.py` (see README.md here).
Needs `rsvg-convert` and `magick` (ImageMagick) for the bitmaps."""

import re
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
BOX = "517.255"
SURFACE = "#18181B"

if len(sys.argv) != 2:
    sys.exit(__doc__)
D = Path(sys.argv[1]).read_text().strip()


def svg(fill, extra=""):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {BOX} {BOX}"{extra}>'
            f'<path fill="{fill}" d="{D}"/></svg>\n')


# desktop: the ball of the app (splash, who serves)
(REPO / "desktop/assets/ball.svg").write_text(svg("#FFFFFF"))
# web: header and footer (an Astro component: size from its props), favicon
(REPO / "web/src/assets/theme-images/logo.svg").write_text(svg("#ffffff"))
(REPO / "web/public/favicon.svg").write_text(svg("#ffffff", ' width="32" height="32"'))

# android: same pathData, same box, in the three vectors
for name in ("ic_launcher_foreground", "splash_logo", "ic_ball"):
    p = REPO / f"android/app/src/main/res/drawable/{name}.xml"
    text = p.read_text()
    new, n = re.subn(r'android:pathData="[^"]*"', f'android:pathData="{D}"', text)
    if n != 1:
        sys.exit(f"{p}: {n} pathData instead of one")
    p.write_text(new)

with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp)
    white = tmp / "ball.svg"
    white.write_text(svg("#FFFFFF"))

    def render(size, out, background=None, inset=0.0):
        """The ball, white, size px; inset = margin as a fraction of the size."""
        ball = int(round(size * (1 - 2 * inset)))
        png = tmp / f"ball_{size}.png"
        subprocess.run(["rsvg-convert", "-w", str(ball), "-h", str(ball), str(white), "-o", str(png)],
                       check=True)
        subprocess.run(["magick", "-size", f"{size}x{size}", f"xc:{background or 'none'}", str(png),
                        "-gravity", "center", "-composite", "-define", "png:color-type=6", str(out)],
                       check=True)

    # web: the manifest's icons (transparent), the apple touch icon (opaque)
    render(192, REPO / "web/public/192.png")
    render(512, REPO / "web/public/512.png")
    render(180, REPO / "web/public/apple-touch-icon.png", SURFACE, 0.15)

    # desktop: the icon of the Windows executable
    parts = []
    for s in (16, 24, 32, 48, 64, 72, 96, 128, 256):
        render(s, tmp / f"ico_{s}.png")
        parts.append(str(tmp / f"ico_{s}.png"))
    subprocess.run(["magick", *parts, str(REPO / "desktop/assets/scout4all.ico")], check=True)

print("done; the Play icon and feature graphic: android/fastlane/graphics.py")
