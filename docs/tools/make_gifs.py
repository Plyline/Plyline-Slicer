"""Regenerates the animated GIFs in docs/images/ (layer-by-layer build-up of the slicer's output).

    python docs/tools/make_gifs.py --cli PATH/TO/plyline-cli[.exe] [--work DIR] [--only NAME ...]

Run it from the repository root, like make_images.py (it uses the same models, presets and
renderers). NAME is a GIF name without the extension, e.g. --only infill-patterns hero.
Each GIF uses one shared 256-colour palette (no flicker between frames), loops forever and
holds its last frame a little longer.
"""

import argparse
import math
import os
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from PIL import Image, ImageDraw  # noqa: E402

import make_images as mi  # noqa: E402
import models  # noqa: E402
import render_gcode as rg  # noqa: E402

OUT = mi.OUT


# ---------------------------------------------------------------- helpers

def save_gif(frames, name, ms=110, hold=1600, durations=None):
    """frames: RGB images of the same size. The palette comes from a sample of the frames."""
    sample = frames[:: max(1, len(frames) // 6)] + [frames[-1]]
    w, h = frames[0].size
    sheet = Image.new("RGB", (w, h * len(sample)))
    for i, f in enumerate(sample):
        sheet.paste(f, (0, i * h))
    pal = sheet.quantize(colors=256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE)
    q = [f.quantize(palette=pal, dither=Image.Dither.NONE) for f in frames]
    durations = list(durations or [ms] * len(frames))
    durations[-1] = max(durations[-1], hold)
    path = os.path.join(OUT, name)
    q[0].save(path, save_all=True, append_images=q[1:], duration=durations, loop=0, optimize=True, disposal=1)
    print(f"{path}  {w}x{h}  {len(frames)} frames  {os.path.getsize(path) // 1024} KB")


def label(im, text, xy, size=19, colour=rg.DIM, anchor="mm", bold=False):
    ImageDraw.Draw(im).text(xy, text, fill=colour, font=rg.font(size, bold=bold), anchor=anchor)
    return im


def strip(width, text, h=34, size=19, colour=rg.DIM):
    return label(Image.new("RGB", (width, h), rg.BG), text, (width / 2, h / 2), size, colour)


def titled(im, title, h=34, size=20):
    out = Image.new("RGB", (im.width, im.height + h), rg.BG)
    label(out, title, (im.width / 2, h / 2), size, rg.FG, bold=True)
    out.paste(im, (0, h))
    return out


def picks(n_total, n_frames):
    """n_frames indices spread evenly over 1..n_total (always ending at n_total)."""
    n_frames = min(n_frames, n_total)
    return sorted({max(1, round(n_total * (i + 1) / n_frames)) for i in range(n_frames)})


class Oblique:
    """Incremental version of render_gcode.draw_oblique: draw layers one by one, take snapshots.

    The view is fitted to `layers` (all of them), so the snapshots of a growing print stay aligned."""

    def __init__(self, layers, size_px, az=-35.0, el=35.0, ss=2, box=None, margin=0.06, colour=rg.role_colour):
        self.ca, self.sa = math.cos(math.radians(az)), math.sin(math.radians(az))
        self.ce, self.se = math.cos(math.radians(el)), math.sin(math.radians(el))
        bx0, by0, bx1, by1 = box or rg.bounds(layers)
        self.cx, self.cy = (bx0 + bx1) / 2, (by0 + by1) / 2
        self.colour, self.size = colour, size_px
        pts = []
        for l in layers:
            for s in l.segs[:: max(1, len(l.segs) // 60)]:
                pts.append(self.proj(s[0], s[1], l.z))
        for (x, y) in ((bx0, by0), (bx1, by0), (bx0, by1), (bx1, by1)):
            pts += [self.proj(x, y, layers[0].z - layers[0].h), self.proj(x, y, layers[-1].z)]
        sx0, sx1 = min(p[0] for p in pts), max(p[0] for p in pts)
        sy0, sy1 = min(p[1] for p in pts), max(p[1] for p in pts)
        W, H = size_px[0] * ss, size_px[1] * ss
        self.k = min(W * (1 - 2 * margin) / (sx1 - sx0), H * (1 - 2 * margin) / (sy1 - sy0))
        self.ox = (W - (sx1 - sx0) * self.k) / 2 - sx0 * self.k
        self.oy = (H - (sy1 - sy0) * self.k) / 2 - sy0 * self.k
        self.im = Image.new("RGB", (W, H), rg.BG)
        self.d = ImageDraw.Draw(self.im)

    def rot(self, x, y):
        x, y = x - self.cx, y - self.cy
        return x * self.ca - y * self.sa, x * self.sa + y * self.ca

    def proj(self, x, y, z):
        xr, yr = self.rot(x, y)
        return xr, -(z * self.ce + yr * self.se)

    def add(self, l):
        k, d = self.k, self.d
        drop = l.h * self.ce * k
        segs = sorted(l.segs, key=lambda s: -max(self.rot(s[0], s[1])[1], self.rot(s[2], s[3])[1]))
        for s in segs:
            c = self.colour(s)
            a, b = self.proj(s[0], s[1], l.z), self.proj(s[2], s[3], l.z)
            a = (self.ox + a[0] * k, self.oy + a[1] * k)
            b = (self.ox + b[0] * k, self.oy + b[1] * k)
            lw = max(1.0, s[5] * k * 0.95)
            side = rg.shade(c, 0.55)
            d.line([(a[0], a[1] + drop * 0.5), (b[0], b[1] + drop * 0.5)], fill=side, width=round(lw + 0.5))
            r = lw / 2
            for p in (a, b):
                d.ellipse([p[0] - r, p[1] - r + drop * 0.5, p[0] + r, p[1] + r + drop * 0.5], fill=side)
            d.line([a, b], fill=c, width=round(lw * 0.8))
            r2 = lw * 0.4
            for p in (a, b):
                d.ellipse([p[0] - r2, p[1] - r2, p[0] + r2, p[1] + r2], fill=c)

    def snapshot(self):
        return self.im.resize(self.size, Image.LANCZOS)


def grow_by_z(layer_sets, z_stops, size_px, **kw):
    """Snapshots of several prints growing together: for each z in z_stops one image per print."""
    views = [Oblique(L, size_px, **kw) for L in layer_sets]
    done = [0] * len(layer_sets)
    out = []
    for z in z_stops:
        row = []
        for i, L in enumerate(layer_sets):
            while done[i] < len(L) and L[done[i]].z <= z + 1e-6:
                views[i].add(L[done[i]])
                done[i] += 1
            row.append(views[i].snapshot())
        out.append(row)
    return out


def partial_layer(layer, frac):
    """The first `frac` of the layer's extrusion (by length), and the nozzle position."""
    lens = [math.hypot(s[2] - s[0], s[3] - s[1]) for s in layer.segs]
    goal = sum(lens) * frac
    segs, acc = [], 0.0
    for s, ln in zip(layer.segs, lens):
        if acc + ln <= goal:
            segs.append(s)
            acc += ln
            continue
        t = (goal - acc) / ln if ln > 0 else 0
        x, y = s[0] + (s[2] - s[0]) * t, s[1] + (s[3] - s[1]) * t
        if t > 0:
            segs.append((s[0], s[1], x, y) + tuple(s[4:]))
        return segs, (x, y)
    last = layer.segs[-1]
    return segs, (last[2], last[3])


def sub_layer(layer, segs):
    l = rg.Layer(layer.z, layer.h)
    l.segs = segs
    return l


# ---------------------------------------------------------------- GIFs

def hero(job):
    layers = job.slice("part", "part", "sparse_infill_pattern=gyroid")[:55]
    view = Oblique(layers, (1000, 543))
    frames, stops = [], set(picks(len(layers), 32))
    for i, l in enumerate(layers, 1):
        view.add(l)
        if i in stops:
            frames.append(view.snapshot())
    save_gif(frames, "hero.gif", ms=90, hold=2200)


def feature_types(job):
    layers = job.slice("part", "part", "sparse_infill_pattern=gyroid")
    box = mi.grow(rg.bounds(layers), 0.5)
    chosen = [(0, "First layer"), (39, "Layer 40"), (len(layers) - 1, "Top layer")]
    n = 36
    frames = []
    legend = mi.roles_legend([layers], 3 * 300 + 2 * 16, cols=6)
    for f in range(1, n + 1):
        frac = f / n
        panels = []
        for i, t in chosen:
            segs, nozzle = partial_layer(layers[i], frac)
            im = rg.draw_top(sub_layer(layers[i], segs), box, (300, 300), ss=2)
            if f < n:
                # Nozzle marker.
                x0, y0, x1, y1 = box
                k = min(300 / (x1 - x0), 300 / (y1 - y0))
                px = (300 - (x1 - x0) * k) / 2 + (nozzle[0] - x0) * k
                py = 300 - (300 - (y1 - y0) * k) / 2 - (nozzle[1] - y0) * k
                ImageDraw.Draw(im).ellipse([px - 5, py - 5, px + 5, py + 5], outline=(255, 255, 255), width=2)
            panels.append(mi.panel(im, t, f"Z = {layers[i].z:g} mm"))
        row = rg.stack(panels, "h", gap=16)
        frames.append(mi.pad(rg.stack([row, legend], gap=6), 14))
    save_gif(frames, "feature-types.gif", ms=110, hold=2200)


INFILL = [("lines", "lines"), ("grid", "grid"), ("gyroid", "gyroid"), ("honeycomb", "honeycomb"),
          ("cubic", "cubic"), ("lightning", "lightning"), ("concentric", "concentric")]


def infill(job):
    sets = []
    for key, _ in INFILL:
        sets.append(job.slice("inf_" + key, "block", f"sparse_infill_pattern={key}", "sparse_infill_density=20"))
    n_layers = min(len(L) for L in sets)
    sparse = [i for i in range(n_layers) if any(s[4] == "Internal infill" for L in sets for s in L[i].segs)]
    first, last = max(0, sparse[0] - 1), sparse[-1]
    S = 210
    ghost = lambda s: tuple(round(c * 0.45 + b * 0.55) for c, b in zip(rg.role_colour(s), rg.BG))
    boxes = [mi.grow(rg.bounds(L[5:]), 0.4) for L in sets]
    seen = {s[4] for L in sets for l in L[first:last + 1] for s in l.segs}
    leg_entries = [(rg.ROLE_LABELS[r], rg.hex_rgb(c)) for r, c in rg.ROLE_COLOURS.items() if r in seen]
    frames = []
    for i in range(first, last + 1):
        panels = []
        for (key, title), L, box in zip(INFILL, sets, boxes):
            if i > 0:
                # The previous layer, dimmed, under the current one: shows how the pattern moves.
                prev = rg.draw_top(L[i - 1], box, (S, S), colour=ghost, ss=2)
                cur = rg.draw_top(L[i], box, (S, S), ss=2, bg=(0, 0, 0))
                mask = cur.convert("L").point(lambda v: 255 if v > 12 else 0)
                prev.paste(cur, (0, 0), mask)
                im = prev
            else:
                im = rg.draw_top(L[i], box, (S, S), ss=2)
            panels.append(titled(im, title))
        # Eighth cell: layer counter and legend.
        info = Image.new("RGB", panels[0].size, rg.BG)
        label(info, f"Layer {i + 1}", (S / 2, 46), 30, rg.FG, bold=True)
        label(info, f"of {n_layers}  ·  Z = {sets[0][i].z:.1f} mm", (S / 2, 82), 17)
        leg = rg.legend(leg_entries, S, fnt=rg.font(16), swatch=14, pad=8, cols=1)
        info.paste(leg, (14, 108))
        rows = [rg.stack(panels[:4], "h", gap=14), rg.stack(panels[4:] + [info], "h", gap=14)]
        grid = rg.stack(rows, gap=10)
        head = strip(grid.width, "30 × 30 mm block, 20 % sparse infill  ·  dimmed: the layer below", 32, 18)
        frames.append(mi.pad(rg.stack([head, grid], gap=4), 12))
    durs = [160] * len(frames)
    save_gif(frames, "infill-patterns.gif", durations=durs, hold=2000)


def brick(job):
    sets = [job.slice(name, "wall", "wall_loops=3", *s) for name, s, _, _ in mi.BRICK]
    frames = []
    for n in range(1, 16):
        imgs = [mi.panel(mi.brick_section(L, n).resize((460, 386), Image.LANCZOS), title, sub)
                for L, (_, _, title, sub) in zip(sets, mi.BRICK)]
        row = rg.stack(imgs, "h", gap=30)
        note = strip(row.width, f"Vertical cross-section through a wall (outside on the left), layer {n + 1}")
        frames.append(mi.pad(rg.stack([row, note, mi.brick_legend(row.width)], gap=4), 14))
    save_gif(frames, "brick-layers.gif", ms=260, hold=2400)


def supports(job):
    sets = [job.slice(name, "mushroom", "enable_support=true", f"support_type={typ}")
            for name, typ in (("sup_normal", "normal"), ("sup_tree", "tree"))]
    cap = 14.0
    top = max(L[-1].z for L in sets)
    stops = [round(z * 0.6, 2) for z in range(1, int(top / 0.6) + 1)]
    stops = sorted(set(stops + [cap, top]))
    grids = grow_by_z(sets, stops, (440, 400), el=28)
    leg = mi.roles_legend([[l for l in L if l.z <= cap + 0.01] for L in sets], 2 * 440 + 16, cols=4)
    frames, durs = [], []
    for z, imgs in zip(stops, grids):
        ps = [mi.panel(im, t) for im, t in zip(imgs, ("Normal supports", "Tree supports"))]
        row = rg.stack(ps, "h", gap=16)
        frames.append(mi.pad(rg.stack([row, strip(row.width, f"Z = {min(z, top):.1f} mm"), leg], gap=2), 12))
        durs.append(1800 if abs(z - cap) < 1e-6 else 90)
    save_gif(frames, "supports.gif", durations=durs, hold=2200)


def adaptive(job):
    fixed, adap, lo, hi = mi.adaptive_slices(job)
    top = max(fixed[-1].z, adap[-1].z)
    frames = []
    for z in [top * (i + 1) / 30 for i in range(30)]:
        imgs = []
        for layers, title in ((fixed, "Fixed 0.2 mm layers"), (adap, "Adaptive layer height")):
            cnt = sum(1 for l in layers if l.z <= z + 1e-6)
            im = mi.adaptive_side(layers, lo, hi, z).resize((480, 270), Image.LANCZOS)
            imgs.append(mi.panel(im, title, f"{cnt} layers"))
        row = rg.stack(imgs, "h", gap=16)
        bar = rg.gradient_bar(row.width, lo, hi, "mm", "Layer height (side view of a 40 mm dome)", fmt="{:.2f}")
        frames.append(mi.pad(rg.stack([row, bar], gap=6), 12))
    save_gif(frames, "adaptive-layers.gif", ms=110, hold=2200)


def calibration(job):
    specs = [("temperature", 190, 230, 5, "Temperature tower", "190–230 °C, step 5"),
             ("flow", 0.9, 1.05, 0.025, "Flow", "0.9–1.05, step 0.025"),
             ("pa", 0, 0.1, 0.01, "Pressure advance", "0–0.1, step 0.01"),
             ("retraction", 0.2, 1.6, 0.2, "Retraction", "0.2–1.6 mm, step 0.2")]
    sets = []
    for kind, a, b, st, _, _ in specs:
        job.calib(kind, a, b, st)
        L = rg.parse(os.path.join(job.gcode, f"calib_{kind}.gcode"))
        sets.append([l for l in L if any(s[4] != "Skirt/Brim" for s in l.segs)] or L)
    n = 30
    views = [Oblique(L, (240, 300), el=30) for L in sets]
    done = [0] * len(sets)
    frames = []
    for f in range(1, n + 1):
        ps = []
        for i, (L, sp) in enumerate(zip(sets, specs)):
            goal = math.ceil(len(L) * f / n)
            while done[i] < goal:
                views[i].add(L[done[i]])
                done[i] += 1
            ps.append(mi.panel(views[i].snapshot(), sp[4], sp[5], h_title=40))
        frames.append(mi.pad(rg.stack(ps, "h", gap=10), 12))
    save_gif(frames, "calibration-tests.gif", ms=110, hold=2200)


ALL = {"hero": hero, "feature-types": feature_types, "infill-patterns": infill, "brick-layers": brick,
       "supports": supports, "adaptive-layers": adaptive, "calibration-tests": calibration}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--cli", required=True, help="path to the plyline-cli binary")
    ap.add_argument("--work", default=None, help="working directory for STL and G-code files")
    ap.add_argument("--only", nargs="*", choices=sorted(ALL), help="generate only these GIFs")
    a = ap.parse_args()
    if not os.path.isdir("profiles"):
        sys.exit("run from the repository root (profiles/ not found)")
    work = a.work or tempfile.mkdtemp(prefix="slicer-docs-")
    os.makedirs(OUT, exist_ok=True)
    models.main(os.path.join(work, "models"))
    job = mi.Job(os.path.abspath(a.cli), work)
    for name, fn in ALL.items():
        if not a.only or name in a.only:
            fn(job)


if __name__ == "__main__":
    main()
