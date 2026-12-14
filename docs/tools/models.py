"""Simple watertight test models (binary STL) used to generate the documentation images.

Usage:
    python docs/tools/models.py OUT_DIR

Writes:
    part.stl       rounded 40 x 40 x 20 mm block with a Ø16 mm through hole (hero, feature colours)
    block.stl      30 x 30 x 12 mm block (infill pattern comparison)
    wall.stl       40 x 12 x 8 mm bar (brick layers cross-section)
    star.stl       5-pointed star prism, 8 mm tall
    wedge.stl      40 mm wedge tapering from 3.2 to 0.3 mm (thin walls / gap fill)
    dome.stl       hemisphere R = 20 mm (adaptive layer height)
    mushroom.stl   stem with a wide flat cap (supports)
    wizard_*.stl   the measurement wizard models (same dimensions as crates/slicer/src/calib.rs)

All shapes are built from "rings": closed convex (or star-shaped) polygons with the same
vertex count stacked along Z and stitched with side walls, so they are always closed.
"""

import math
import os
import struct
import sys


def write_stl(path, tris):
    with open(path, "wb") as f:
        f.write(b"docs test model".ljust(80, b" "))
        f.write(struct.pack("<I", len(tris)))
        for a, b, c in tris:
            ux, uy, uz = b[0] - a[0], b[1] - a[1], b[2] - a[2]
            vx, vy, vz = c[0] - a[0], c[1] - a[1], c[2] - a[2]
            n = (uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx)
            ln = math.sqrt(sum(x * x for x in n)) or 1.0
            f.write(struct.pack("<3f", *(x / ln for x in n)))
            for p in (a, b, c):
                f.write(struct.pack("<3f", *p))
            f.write(b"\0\0")


def loft(rings):
    """rings: [(z, [(x, y), ...]), ...] counter-clockwise, same vertex count; caps are fans."""
    n = len(rings[0][1])
    tris = []
    P = [[(x, y, z) for x, y in ring] for z, ring in rings]
    for r in range(len(P) - 1):
        for i in range(n):
            a0, a1 = P[r][i], P[r][(i + 1) % n]
            b0, b1 = P[r + 1][i], P[r + 1][(i + 1) % n]
            tris += [(a0, a1, b1), (a0, b1, b0)]
    bot, top = P[0], P[-1]
    for i in range(1, n - 1):
        tris.append((bot[0], bot[i + 1], bot[i]))
        tris.append((top[0], top[i], top[i + 1]))
    return tris


def tube(outer, inner, h, z0=0.0):
    """Prism with a hole: outer/inner rings with the same vertex count (both CCW, angle-matched)."""
    n = len(outer)
    tris = []
    O0 = [(x, y, z0) for x, y in outer]
    O1 = [(x, y, z0 + h) for x, y in outer]
    I0 = [(x, y, z0) for x, y in inner]
    I1 = [(x, y, z0 + h) for x, y in inner]
    for i in range(n):
        j = (i + 1) % n
        tris += [(O0[i], O0[j], O1[j]), (O0[i], O1[j], O1[i])]  # outer wall
        tris += [(I0[j], I0[i], I1[i]), (I0[j], I1[i], I1[j])]  # inner wall (facing the hole)
        tris += [(O1[i], O1[j], I1[j]), (O1[i], I1[j], I1[i])]  # top annulus
        tris += [(O0[j], O0[i], I0[i]), (O0[j], I0[i], I0[j])]  # bottom annulus
    return tris


def rect(w, d):
    return [(-w / 2, -d / 2), (w / 2, -d / 2), (w / 2, d / 2), (-w / 2, d / 2)]


def box(w, d, h):
    return loft([(0, rect(w, d)), (h, rect(w, d))])


def circle(r, n=96, phase=0.0):
    return [(r * math.cos(phase + 2 * math.pi * i / n), r * math.sin(phase + 2 * math.pi * i / n)) for i in range(n)]


def rounded_square_radial(half, rad, n=128):
    """Rounded square sampled by angle (star-shaped around the centre) – matches circle() sampling."""
    pts = []
    for i in range(n):
        t = 2 * math.pi * i / n
        dx, dy = math.cos(t), math.sin(t)
        # Ray-march to the boundary of the rounded square (signed distance, bisection).
        lo, hi = 0.0, half * 2
        for _ in range(50):
            m = (lo + hi) / 2
            x, y = abs(dx * m), abs(dy * m)
            qx, qy = x - (half - rad), y - (half - rad)
            sd = math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - rad
            lo, hi = (m, hi) if sd < 0 else (lo, m)
        pts.append((dx * lo, dy * lo))
    return pts


def holed_block(w, h, hole, n=96):
    """Square block with a round vertical hole (like holed_block in calib.rs)."""
    outer = []
    for i in range(n):
        t = 2 * math.pi * i / n
        dx, dy = math.cos(t), math.sin(t)
        k = (w / 2) / max(abs(dx), abs(dy))
        outer.append((dx * k, dy * k))
    return tube(outer, circle(hole / 2, n), h)


def star(r_out, r_in, points, h):
    pts = []
    for i in range(points * 2):
        r = r_out if i % 2 == 0 else r_in
        t = math.pi / 2 + math.pi * i / points
        pts.append((r * math.cos(t), r * math.sin(t)))
    # A star is not convex: a fan from the first vertex would be wrong, so build caps from the centre.
    n = len(pts)
    tris = []
    for i in range(n):
        j = (i + 1) % n
        a0, a1 = (*pts[i], 0.0), (*pts[j], 0.0)
        b0, b1 = (*pts[i], h), (*pts[j], h)
        tris += [(a0, a1, b1), (a0, b1, b0)]
        tris.append(((0.0, 0.0, 0.0), a1, a0))
        tris.append(((0.0, 0.0, h), b0, b1))
    return tris


def dome(r, rings=48, n=96):
    lev = []
    for k in range(rings + 1):
        phi = (math.pi / 2) * k / rings
        z, rr = r * math.sin(phi), max(r * math.cos(phi), 0.05)
        lev.append((z, circle(rr, n)))
    return loft(lev)


def mushroom():
    stem, cap = 5.0, 18.0
    return loft([
        (0, circle(stem, 64)),
        (14, circle(stem, 64)),
        (14, circle(cap, 64)),  # flat, horizontal cap underside -> needs support
        (18, circle(cap, 64)),
    ])


def main(out):
    os.makedirs(out, exist_ok=True)
    w = lambda name, tris: write_stl(os.path.join(out, name), tris)
    w("part.stl", tube(rounded_square_radial(20, 6), circle(8, 128, 0.0), 20))
    w("block.stl", box(30, 30, 12))
    w("wall.stl", box(40, 12, 8))
    w("star.stl", star(18, 6, 5, 8))
    # Wedge tapering from 3.2 mm to 0.3 mm: regular walls -> gap fill -> single thin wall.
    w("wedge.stl", loft([(0, [(-20, -1.6), (20, -0.15), (20, 0.15), (-20, 1.6)]),
                         (6, [(-20, -1.6), (20, -0.15), (20, 0.15), (-20, 1.6)])]))
    w("dome.stl", dome(20))
    w("mushroom.stl", mushroom())
    # Measurement wizard models (dimensions from crates/slicer/src/calib.rs).
    w("wizard_bar_x.stl", box(60, 12, 20))
    w("wizard_bar_y.stl", box(12, 60, 20))
    for d in (6, 10, 15):
        w(f"wizard_hole_{d}.stl", holed_block(d + 10, 6, d))
    for d in (6, 10, 14):
        tris = holed_block(d + 10, 10, d)
        # Rotate 90° about X: the hole axis runs along Y, parallel to the bed.
        rot = [tuple((p[0], -p[2], p[1]) for p in t) for t in tris]
        w(f"wizard_hhole_{d}.stl", rot)
    w("wizard_foot.stl", box(20, 20, 10))
    w("wizard_wall.stl", box(30, 30, 15))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print(__doc__)
        sys.exit(1)
    main(sys.argv[1])
