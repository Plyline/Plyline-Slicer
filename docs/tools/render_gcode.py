"""Render G-code produced by the slicer to PNG images (Pillow only).

The G-code is read using the comments the slicer writes:
    ;LAYER_CHANGE / ;Z:<z> / ;HEIGHT:<h>   start of a layer
    ;TYPE:<feature>                        feature (line type) of the following moves
    ;WIDTH:<w>                             line width of the following moves
Extrusion moves are G1 with a positive E (relative E, M83) or an increasing E (M82).

Command line (quick look at a single file):
    python docs/tools/render_gcode.py top     FILE.gcode OUT.png [--layer N]
    python docs/tools/render_gcode.py oblique FILE.gcode OUT.png [--upto N]
    python docs/tools/render_gcode.py speed   FILE.gcode OUT.png [--layer N]
Layers are numbered from 1. The documentation images are produced by make_images.py,
which uses the functions below.
"""

import math
import re
import sys

from PIL import Image, ImageDraw, ImageFont

BG = (43, 43, 43)
FG = (220, 222, 226)
DIM = (150, 154, 160)

# Feature colours: the same as ROLE_INFO in app/src/lib/api.ts (preview "Line type" mode).
ROLE_COLOURS = {
    "External perimeter": "#f0a04b",
    "Perimeter": "#e6dc5a",
    "Gap fill": "#ffffff",
    "Internal infill": "#c85050",
    "Solid infill": "#a05adc",
    "Top solid infill": "#f050a0",
    "Bridge infill": "#50a0f0",
    "Internal bridge infill": "#7a8ce6",
    "Support material": "#4fc3c8",
    "Support material interface": "#2878aa",
    "Ironing": "#ff9a9a",
    "Skirt/Brim": "#5ac878",
    "Wipe tower": "#9aa4b0",
}
# Names shown in the app legend.
ROLE_LABELS = {
    "External perimeter": "Outer wall",
    "Perimeter": "Inner wall",
    "Gap fill": "Gap fill",
    "Internal infill": "Sparse infill",
    "Solid infill": "Solid infill",
    "Top solid infill": "Top surface",
    "Bridge infill": "Bridge",
    "Internal bridge infill": "Internal bridge",
    "Support material": "Support",
    "Support material interface": "Support interface",
    "Ironing": "Ironing",
    "Skirt/Brim": "Skirt / brim",
    "Wipe tower": "Wipe tower",
}
# Preview gradient (app/src/lib/preview.ts).
GRADIENT = ["#0b3b8c", "#1f78d1", "#2fc4cf", "#46cf6b", "#e3dc3c", "#f08a2c", "#e03a2f"]


def hex_rgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def gradient(t):
    t = min(1.0, max(0.0, t)) * (len(GRADIENT) - 1)
    i = min(len(GRADIENT) - 2, int(t))
    a, b = hex_rgb(GRADIENT[i]), hex_rgb(GRADIENT[i + 1])
    f = t - i
    return tuple(round(a[k] + (b[k] - a[k]) * f) for k in range(3))


def shade(rgb, k):
    return tuple(max(0, min(255, round(c * k))) for c in rgb)


def font(size, bold=False):
    names = (["segoeuib.ttf", "DejaVuSans-Bold.ttf", "arialbd.ttf"] if bold
             else ["segoeui.ttf", "DejaVuSans.ttf", "arial.ttf"])
    for n in names:
        try:
            return ImageFont.truetype(n, size)
        except OSError:
            pass
    return ImageFont.load_default(size)


class Layer:
    __slots__ = ("z", "h", "segs")

    def __init__(self, z, h):
        self.z, self.h, self.segs = z, h, []


def parse(path):
    """List of layers; each segment is (x0, y0, x1, y1, role, width, speed_mm_s)."""
    layers = []
    x = y = 0.0
    e_abs = 0.0
    relative = True
    role, width, feed = "", 0.45, 0.0
    num = re.compile(r"([XYZEF])(-?[\d.]+)")
    pending_z = None
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            if line.startswith(";"):
                if line.startswith(";Z:"):
                    pending_z = float(line[3:])
                    layers.append(Layer(pending_z, 0.2))
                elif line.startswith(";HEIGHT:") and layers:
                    layers[-1].h = float(line[8:])
                elif line.startswith(";TYPE:"):
                    role = line[6:].strip()
                elif line.startswith(";WIDTH:"):
                    width = float(line[7:])
                continue
            if line.startswith("M83"):
                relative = True
            elif line.startswith("M82"):
                relative = False
            elif line.startswith("G92"):
                m = dict(num.findall(line.split(";")[0]))
                if "E" in m:
                    e_abs = float(m["E"])
            elif line.startswith(("G0 ", "G1 ")):
                m = dict(num.findall(line.split(";")[0]))
                if "F" in m:
                    feed = float(m["F"]) / 60.0
                nx, ny = float(m.get("X", x)), float(m.get("Y", y))
                extr = False
                if "E" in m:
                    e = float(m["E"])
                    if relative:
                        extr = e > 0
                    else:
                        extr = e > e_abs
                        e_abs = e
                if extr and layers and (nx != x or ny != y):
                    layers[-1].segs.append((x, y, nx, ny, role, width, feed))
                x, y = nx, ny
    return [l for l in layers if l.segs]


def bounds(layers, roles=None):
    xs, ys = [], []
    for l in layers:
        for s in l.segs:
            if roles is None or s[4] in roles:
                xs += [s[0], s[2]]
                ys += [s[1], s[3]]
    return min(xs), min(ys), max(xs), max(ys)


def role_colour(seg):
    return hex_rgb(ROLE_COLOURS.get(seg[4], "#888888"))


def draw_top(layer, box, size_px, colour=role_colour, ss=3, bg=BG, line_scale=0.92):
    """Top-down render of one layer; box = (x0, y0, x1, y1) in mm; lines drawn with their real width."""
    x0, y0, x1, y1 = box
    w_px, h_px = size_px
    k = min(w_px / (x1 - x0), h_px / (y1 - y0)) * ss
    W, H = w_px * ss, h_px * ss
    ox = (W - (x1 - x0) * k) / 2
    oy = (H - (y1 - y0) * k) / 2
    im = Image.new("RGB", (W, H), bg)
    d = ImageDraw.Draw(im)
    P = lambda px, py: (ox + (px - x0) * k, H - oy - (py - y0) * k)
    for s in layer.segs:
        c = colour(s)
        lw = max(1.0, s[5] * k * line_scale)
        a, b = P(s[0], s[1]), P(s[2], s[3])
        d.line([a, b], fill=c, width=round(lw))
        r = lw / 2
        for p in (a, b):
            d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=c)
    return im.resize(size_px, Image.LANCZOS)


def draw_layer(d, segs, z, drop, k, ox, oy, proj, colour, depth):
    """One layer of beads in two passes: all sides (darker) first, then all tops. Consecutive
    segments of one colour that touch are drawn as one polyline with rounded joints – per-segment
    end caps lined up at the vertices of curves layer after layer and left vertical stripes."""
    chains = []  # [points on screen, colour, width, depth]
    last = None
    for s in segs:
        c = colour(s)
        a, b = proj(s[0], s[1], z), proj(s[2], s[3], z)
        a = (ox + a[0] * k, oy + a[1] * k)
        b = (ox + b[0] * k, oy + b[1] * k)
        lw = max(1.0, s[5] * k * 0.95)
        if last and last[1] == c and abs(last[2] - lw) < 0.01 and math.dist(last[0][-1], a) < 0.5:
            last[0].append(b)
            last[3] = max(last[3], depth(s))
        else:
            last = [[a, b], c, lw, depth(s)]
            chains.append(last)
    chains.sort(key=lambda ch: -ch[3])  # painter's order: far first
    for pts, c, lw, _ in chains:
        side = shade(c, 0.55)
        dp = [(x, y + drop * 0.5) for x, y in pts]
        d.line(dp, fill=side, width=round(lw), joint="curve")
        r = lw / 2
        for p in (dp[0], dp[-1]):
            d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=side)
    for pts, c, lw, _ in chains:
        w = round(lw * 0.8)
        d.line(pts, fill=c, width=w, joint="curve")
        r2 = w / 2
        for p in (pts[0], pts[-1]):
            d.ellipse([p[0] - r2, p[1] - r2, p[0] + r2, p[1] + r2], fill=c)


def draw_oblique(layers, size_px, az=-35.0, el=35.0, colour=role_colour, ss=2, bg=BG, box=None, margin=0.06):
    """Oblique 3D render of layers (painter's order: bottom to top, far to near)."""
    ca, sa = math.cos(math.radians(az)), math.sin(math.radians(az))
    ce, se = math.cos(math.radians(el)), math.sin(math.radians(el))
    bx0, by0, bx1, by1 = box or bounds(layers)
    cx, cy = (bx0 + bx1) / 2, (by0 + by1) / 2

    def rot(x, y):
        x, y = x - cx, y - cy
        return x * ca - y * sa, x * sa + y * ca  # (screen x, depth)

    def proj(x, y, z):
        xr, yr = rot(x, y)
        return xr, -(z * ce + yr * se)

    # Screen bounds.
    pts = []
    for l in (layers[0], layers[-1]):
        for s in l.segs[:: max(1, len(l.segs) // 400)]:
            pts.append(proj(s[0], s[1], l.z))
    for (x, y) in ((bx0, by0), (bx1, by0), (bx0, by1), (bx1, by1)):
        pts += [proj(x, y, layers[0].z - layers[0].h), proj(x, y, layers[-1].z)]
    sx0, sx1 = min(p[0] for p in pts), max(p[0] for p in pts)
    sy0, sy1 = min(p[1] for p in pts), max(p[1] for p in pts)
    w_px, h_px = size_px
    W, H = w_px * ss, h_px * ss
    k = min(W * (1 - 2 * margin) / (sx1 - sx0), H * (1 - 2 * margin) / (sy1 - sy0))
    ox = (W - (sx1 - sx0) * k) / 2 - sx0 * k
    oy = (H - (sy1 - sy0) * k) / 2 - sy0 * k
    im = Image.new("RGB", (W, H), bg)
    d = ImageDraw.Draw(im)
    for li, l in enumerate(layers):
        drop = l.h * ce * k  # visible side of a bead
        draw_layer(d, l.segs, l.z, drop, k, ox, oy, proj, colour,
                   lambda s: max(rot(s[0], s[1])[1], rot(s[2], s[3])[1]))
    return im.resize(size_px, Image.LANCZOS)


def section(layers, axis="x", at=0.0):
    """Cross-section with the plane axis = at: [(u, z, h, width, role)] (u – the other axis)."""
    out = []
    for l in layers:
        for s in l.segs:
            a0, a1 = (s[0], s[2]) if axis == "x" else (s[1], s[3])
            b0, b1 = (s[1], s[3]) if axis == "x" else (s[0], s[2])
            if (a0 - at) * (a1 - at) < 0:
                t = (at - a0) / (a1 - a0)
                out.append((b0 + (b1 - b0) * t, l.z, l.h, s[5], s[4]))
    return out


def legend(entries, width, fnt=None, swatch=18, pad=14, cols=None, bg=BG):
    """Legend strip: entries = [(label, rgb)]."""
    fnt = fnt or font(20)
    cols = cols or len(entries)
    cell = (width - 2 * pad) // cols
    rows = math.ceil(len(entries) / cols)
    line_h = swatch + 14
    im = Image.new("RGB", (width, rows * line_h + 2 * pad - 14), bg)
    d = ImageDraw.Draw(im)
    for i, (label, rgb) in enumerate(entries):
        cx = pad + (i % cols) * cell
        cy = pad + (i // cols) * line_h
        d.rounded_rectangle([cx, cy, cx + swatch, cy + swatch], radius=4, fill=rgb)
        d.text((cx + swatch + 10, cy + swatch / 2), label, fill=FG, font=fnt, anchor="lm")
    return im


def gradient_bar(width, lo, hi, unit, title, fnt=None, bg=BG, fmt="{:.0f}"):
    fnt = fnt or font(20)
    im = Image.new("RGB", (width, 74), bg)
    d = ImageDraw.Draw(im)
    x0, x1, y0 = 160, width - 160, 14
    for x in range(x0, x1):
        d.line([(x, y0), (x, y0 + 18)], fill=gradient((x - x0) / (x1 - x0)))
    d.text((x0 - 14, y0 + 9), fmt.format(lo) + f" {unit}", fill=FG, font=fnt, anchor="rm")
    d.text((x1 + 14, y0 + 9), fmt.format(hi) + f" {unit}", fill=FG, font=fnt, anchor="lm")
    d.text((width / 2, y0 + 44), title, fill=DIM, font=fnt, anchor="mm")
    return im


def caption(im, text, fnt=None, pos="top", colour=FG):
    fnt = fnt or font(22, bold=True)
    d = ImageDraw.Draw(im)
    if pos == "top":
        d.text((im.width / 2, 22), text, fill=colour, font=fnt, anchor="mm")
    else:
        d.text((im.width / 2, im.height - 22), text, fill=colour, font=fnt, anchor="mm")
    return im


def stack(images, direction="v", bg=BG, gap=0):
    if direction == "v":
        W = max(i.width for i in images)
        H = sum(i.height for i in images) + gap * (len(images) - 1)
        out = Image.new("RGB", (W, H), bg)
        y = 0
        for i in images:
            out.paste(i, ((W - i.width) // 2, y))
            y += i.height + gap
    else:
        W = sum(i.width for i in images) + gap * (len(images) - 1)
        H = max(i.height for i in images)
        out = Image.new("RGB", (W, H), bg)
        x = 0
        for i in images:
            out.paste(i, (x, (H - i.height) // 2))
            x += i.width + gap
    return out


def speed_colour(lo, hi):
    return lambda s: gradient((s[6] - lo) / max(1e-9, hi - lo))


def _main(argv):
    if len(argv) < 3:
        print(__doc__)
        return 1
    mode, path, out = argv[0], argv[1], argv[2]
    opt = dict(zip(argv[3::2], argv[4::2]))
    layers = parse(path)
    if mode == "top":
        n = int(opt.get("--layer", len(layers) // 2)) - 1
        box = bounds(layers)
        im = draw_top(layers[n], (box[0] - 1, box[1] - 1, box[2] + 1, box[3] + 1), (1200, 1200))
    elif mode == "oblique":
        n = int(opt.get("--upto", len(layers)))
        im = draw_oblique(layers[:n], (1400, 900))
    elif mode == "speed":
        n = int(opt.get("--layer", len(layers) // 2)) - 1
        sp = [s[6] for s in layers[n].segs]
        box = bounds(layers)
        im = draw_top(layers[n], (box[0] - 1, box[1] - 1, box[2] + 1, box[3] + 1), (1200, 1200),
                      colour=speed_colour(min(sp), max(sp)))
    else:
        print(__doc__)
        return 1
    im.save(out, optimize=True)
    print(f"{out}: {len(layers)} layers")
    return 0


if __name__ == "__main__":
    sys.exit(_main(sys.argv[1:]))
