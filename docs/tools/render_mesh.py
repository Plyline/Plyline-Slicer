"""Shaded render of STL meshes (flat shading, painter's algorithm, Pillow only).

Command line:
    python docs/tools/render_mesh.py MODEL.stl OUT.png [--az -35] [--el 30]
Used by make_images.py for the calibration model images.
"""

import math
import struct
import sys

from PIL import Image, ImageDraw

BG = (43, 43, 43)


def load_stl(path):
    data = open(path, "rb").read()
    if data[:5] == b"solid" and b"facet" in data[:400]:
        tris, cur = [], []
        for line in data.decode("ascii", "replace").splitlines():
            p = line.split()
            if p and p[0] == "vertex":
                cur.append(tuple(float(v) for v in p[1:4]))
                if len(cur) == 3:
                    tris.append(tuple(cur))
                    cur = []
        return tris
    n = struct.unpack_from("<I", data, 80)[0]
    tris = []
    for i in range(n):
        v = struct.unpack_from("<12f", data, 84 + i * 50)
        tris.append(((v[3], v[4], v[5]), (v[6], v[7], v[8]), (v[9], v[10], v[11])))
    return tris


def translate(tris, dx, dy, dz):
    return [tuple((p[0] + dx, p[1] + dy, p[2] + dz) for p in t) for t in tris]


def on_bed(tris):
    """Moves the mesh so that it stands on Z = 0, centred in XY."""
    xs = [p[0] for t in tris for p in t]
    ys = [p[1] for t in tris for p in t]
    zs = [p[2] for t in tris for p in t]
    return translate(tris, -(min(xs) + max(xs)) / 2, -(min(ys) + max(ys)) / 2, -min(zs))


def render(tris, size_px, colour=(235, 150, 70), az=-35.0, el=30.0, ss=2, bg=BG, margin=0.08,
           bed=True, scale=None):
    """Returns (image, mm-to-px scale). Pass `scale` to render several models at the same scale."""
    ca, sa = math.cos(math.radians(az)), math.sin(math.radians(az))
    ce, se = math.cos(math.radians(el)), math.sin(math.radians(el))

    def rot(p):
        x, y, z = p
        xr, yr = x * ca - y * sa, x * sa + y * ca
        return xr, -(z * ce + yr * se), yr * ce - z * se  # screen x, screen y, depth

    light = (-0.45, -0.6, 0.66)
    ln = math.sqrt(sum(c * c for c in light))
    light = tuple(c / ln for c in light)
    faces = []
    for t in tris:
        a, b, c = t
        u = [b[i] - a[i] for i in range(3)]
        v = [c[i] - a[i] for i in range(3)]
        n = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
        nl = math.sqrt(sum(x * x for x in n))
        if nl < 1e-12:
            continue
        n = tuple(x / nl for x in n)
        pr = [rot(p) for p in t]
        # Back-face culling: view direction in model space.
        if (n[0] * sa + n[1] * ca) * ce - n[2] * se >= 0:
            continue
        diff = max(0.0, sum(n[i] * light[i] for i in range(3)))
        k = 0.38 + 0.62 * diff
        faces.append((sum(p[2] for p in pr) / 3, pr, k))
    xs = [p[0] for f in faces for p in f[1]]
    ys = [p[1] for f in faces for p in f[1]]
    w_px, h_px = size_px
    W, H = w_px * ss, h_px * ss
    if scale is None:
        k = min(W * (1 - 2 * margin) / (max(xs) - min(xs)), H * (1 - 2 * margin) / (max(ys) - min(ys)))
    else:
        k = scale * ss
    ox = W / 2 - (min(xs) + max(xs)) / 2 * k
    oy = H / 2 - (min(ys) + max(ys)) / 2 * k
    im = Image.new("RGB", (W, H), bg)
    d = ImageDraw.Draw(im)
    if bed:
        # Faint bed outline under the model.
        bx = [p[0] for t in tris for p in t]
        by = [p[1] for t in tris for p in t]
        m = 4.0
        corners = [(min(bx) - m, min(by) - m, 0), (max(bx) + m, min(by) - m, 0),
                   (max(bx) + m, max(by) + m, 0), (min(bx) - m, max(by) + m, 0)]
        poly = [(ox + rot(p)[0] * k, oy + rot(p)[1] * k) for p in corners]
        d.polygon(poly, fill=(52, 54, 58), outline=(70, 73, 78))
    for depth, pr, sh in sorted(faces, key=lambda f: -f[0]):
        c = tuple(round(colour[i] * sh) for i in range(3))
        d.polygon([(ox + p[0] * k, oy + p[1] * k) for p in pr], fill=c, outline=c)
    return im.resize(size_px, Image.LANCZOS), k / ss


def _main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 1
    opt = dict(zip(argv[2::2], argv[3::2]))
    tris = on_bed(load_stl(argv[0]))
    im, _ = render(tris, (1200, 900), az=float(opt.get("--az", -35)), el=float(opt.get("--el", 30)))
    im.save(argv[1], optimize=True)
    return 0


if __name__ == "__main__":
    sys.exit(_main(sys.argv[1:]))
