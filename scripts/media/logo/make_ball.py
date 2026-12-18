"""The ball of Scout4All: a white disk with three pairs of seams, as a single
filled path (seams are holes), in the 517.255 box every consumer of the logo
is drawn in. Prints the path data, for `apply.py` (see README.md here)."""

import math
import sys

import pathops

BOX = 517.255
R = BOX / 2
K = BOX / 100  # design units (0..100) to the box
DESIGN_R = 32  # the radius of the ball in the proposal's coordinates
STROKE = 4.5


def to_box(x, y):
    # proposal coordinates (ball r=32 at 50,50) -> 0..100 with ball r=50 -> box
    s = 50 / DESIGN_R
    return ((50 + (x - 50) * s) * K, (50 + (y - 50) * s) * K)


def rot(x, y, deg):
    a = math.radians(deg)
    dx, dy = x - 50, y - 50
    return (50 + dx * math.cos(a) - dy * math.sin(a), 50 + dx * math.sin(a) + dy * math.cos(a))


SEAMS = [
    [(50, 50), (50, 36), (58, 24), (72, 18)],
    [(38, 44), (36, 32), (42, 20), (52, 14)],
]


def disk():
    p = pathops.Path()
    # four cubic arcs
    c = 0.5522847498 * R
    p.moveTo(R, 0)
    p.cubicTo(R + c, 0, BOX, R - c, BOX, R)
    p.cubicTo(BOX, R + c, R + c, BOX, R, BOX)
    p.cubicTo(R - c, BOX, 0, R + c, 0, R)
    p.cubicTo(0, R - c, R - c, 0, R, 0)
    p.close()
    return p


def seams():
    width = STROKE * (50 / DESIGN_R) * K
    out = pathops.Path()
    for deg in (0, 120, 240):
        for seam in SEAMS:
            pts = [to_box(*rot(x, y, deg)) for x, y in seam]
            s = pathops.Path()
            s.moveTo(*pts[0])
            s.cubicTo(*pts[1], *pts[2], *pts[3])
            s.stroke(width, pathops.LineCap.ROUND_CAP, pathops.LineJoin.ROUND_JOIN, 4)
            s.convertConicsToQuads()
            out = pathops.op(out, s, pathops.PathOp.UNION)
    return out


def svg_d(path):
    parts = []
    for verb, pts in path.segments:
        f = lambda p: f"{p[0]:.3f},{p[1]:.3f}"
        if verb == "moveTo":
            parts.append("M" + f(pts[0]))
        elif verb == "lineTo":
            parts.append("L" + f(pts[0]))
        elif verb == "qCurveTo":
            for c, e in pathops.decompose_quadratic_segment(tuple(pts)):
                parts.append("Q" + f(c) + " " + f(e))
        elif verb == "curveTo":
            parts.append("C" + " ".join(f(p) for p in pts))
        elif verb == "closePath":
            parts.append("Z")
        else:
            raise SystemExit(f"unexpected verb {verb}")
    return "".join(parts)


ball = pathops.op(disk(), seams(), pathops.PathOp.DIFFERENCE)
d = svg_d(ball)
sys.stdout.write(d + "\n")
