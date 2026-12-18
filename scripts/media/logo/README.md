# The ball of the logo

A white disk with three pairs of seams, as one filled path (the seams are
holes), in a box of 517.255: every file that shows the logo draws it in that
box, so changing the ball changes no code.

Two steps: `make_ball.py` draws the path, `apply.py` puts it in the files.

```sh
# once: a virtual environment with skia-pathops, to draw the path
python3 -m venv /tmp/ball-venv
/tmp/ball-venv/bin/pip install skia-pathops

/tmp/ball-venv/bin/python -I scripts/media/logo/make_ball.py > /tmp/ball.txt
python3 -I scripts/media/logo/apply.py /tmp/ball.txt
```

`apply.py` needs `rsvg-convert` (librsvg) and `magick` (ImageMagick), and
writes:

- desktop: `desktop/assets/ball.svg` (start, who serves) and
  `scout4all.ico` (the Windows executable, 16 to 256 px);
- Android: the `pathData` of `ic_launcher_foreground` (the icon, also
  monochrome), `splash_logo` (start) and `ic_ball` (who serves, video
  montages) in `android/app/src/main/res/drawable/`;
- site: `web/src/assets/theme-images/logo.svg` (header and footer),
  `web/public/favicon.svg`, `192.png`, `512.png`, `apple-touch-icon.png`.

Then, from the new vectors:

- the Play icon and feature graphic: `android/fastlane/graphics.py`;
- the screenshots and videos of the site and of Play that show the ball,
  and the social preview: the scripts in `scripts/media/`.

Outside the repository, by hand: the logo of the OAuth App on GitHub and the
avatar of the `scoutforall` organization (the repositories have no social
preview of their own: GitHub shows the avatar).
