"""Regenerates every PNG in docs/images/ from scratch.

    python docs/tools/make_images.py --cli PATH/TO/plyline-cli[.exe] [--work DIR]

Run it from the repository root (the CLI reads the system presets from profiles/).
Steps: generate test models (models.py) -> slice them with plyline-cli -> render the
G-code (render_gcode.py) and meshes (render_mesh.py) -> docs/images/*.png.
Needs Python 3.9+ and Pillow. The working directory (default: a temporary folder) keeps
the STL and G-code files.
"""

import argparse
import os
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from PIL import Image, ImageDraw  # noqa: E402

import models  # noqa: E402
import render_gcode as rg  # noqa: E402
import render_mesh as rm  # noqa: E402

OUT = os.path.join("docs", "images")
PRESETS = ["--printer", "creality.k1.0.4", "--filament", "generic.filament.pla",
           "--process", "generic.process.0.20.0.4"]


class Job:
    def __init__(self, cli, work):
        self.cli, self.work = cli, work
        self.models = os.path.join(work, "models")
        self.gcode = os.path.join(work, "gcode")
        os.makedirs(self.gcode, exist_ok=True)

    def slice(self, name, model, *sets):
        out = os.path.join(self.gcode, name + ".gcode")
        args = [self.cli, "slice", os.path.join(self.models, model + ".stl"), *PRESETS]
        for s in sets:
            args += ["--set", s]
        subprocess.run(args + ["-o", out], check=True, capture_output=True)
        return rg.parse(out)

    def calib(self, kind, start, end, step):
        stl = os.path.join(self.models, f"calib_{kind}.stl")
        out = os.path.join(self.gcode, f"calib_{kind}.gcode")
        subprocess.run([self.cli, "calib", kind, "--start", str(start), "--end", str(end), "--step", str(step),
                        *PRESETS, "-o", out, "--stl", stl], check=True, capture_output=True)
        return stl


def save(im, name):
    path = os.path.join(OUT, name)
    im.save(path, optimize=True)
    if os.path.getsize(path) > 380 * 1024:
        # Large renders: a 256-colour palette keeps the file small (no visible banding on these images).
        im.quantize(colors=256, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE).save(path, optimize=True)
    print(f"{path}  {im.width}x{im.height}  {os.path.getsize(path) // 1024} KB")


def panel(im, title, sub=None, h_title=48):
    out = Image.new("RGB", (im.width, im.height + h_title + (28 if sub else 0)), rg.BG)
    d = ImageDraw.Draw(out)
    d.text((im.width / 2, 26), title, fill=rg.FG, font=rg.font(24, bold=True), anchor="mm")
    if sub:
        d.text((im.width / 2, 58), sub, fill=rg.DIM, font=rg.font(19), anchor="mm")
    out.paste(im, (0, out.height - im.height))
    return out


def pad(im, px=20):
    out = Image.new("RGB", (im.width + 2 * px, im.height + 2 * px), rg.BG)
    out.paste(im, (px, px))
    return out


def roles_legend(layers_list, width, cols=None):
    """Legend of the features that occur in the given layers (list of layer lists)."""
    seen = []
    for layers in layers_list:
        for l in layers:
            for s in l.segs:
                if s[4] not in seen:
                    seen.append(s[4])
    order = [r for r in rg.ROLE_COLOURS if r in seen]
    return rg.legend([(rg.ROLE_LABELS[r], rg.hex_rgb(rg.ROLE_COLOURS[r])) for r in order], width,
                     cols=cols or min(len(order), 5))


def grow(box, m):
    return (box[0] - m, box[1] - m, box[2] + m, box[3] + m)


# ---------------------------------------------------------------- images

def hero(job):
    layers = job.slice("part", "part", "sparse_infill_pattern=gyroid")
    save(rg.draw_oblique(layers[:55], (1400, 760)), "hero.png")
    return layers


def feature_types(layers):
    box = grow(rg.bounds(layers), 0.5)
    picks = [(0, "First layer"), (39, "Layer 40"), (len(layers) - 1, "Top layer")]
    panels = [panel(rg.draw_top(layers[i], box, (440, 440)), t, f"Z = {layers[i].z:g} mm") for i, t in picks]
    row = rg.stack(panels, "h", gap=20)
    save(pad(rg.stack([row, roles_legend([layers], row.width, cols=6)], gap=10)), "feature-types.png")


def preview_speed(layers):
    sp = [s[6] for l in layers[:55] for s in l.segs]
    lo, hi = min(sp), max(sp)
    im = rg.draw_oblique(layers[:55], (1200, 660), colour=rg.speed_colour(lo, hi))
    bar = rg.gradient_bar(1200, lo, hi, "mm/s", "Speed (preview colour mode)")
    save(rg.stack([im, bar]), "preview-speed.png")


def infill(job):
    names = [("lines", "lines / rectilinear"), ("grid", "grid"), ("gyroid", "gyroid"), ("honeycomb", "honeycomb"),
             ("cubic", "cubic"), ("lightning", "lightning"), ("concentric", "concentric")]
    panels, all_layers, shown = [], [], []
    for key, label in names:
        layers = job.slice("inf_" + key, "block", f"sparse_infill_pattern={key}", "sparse_infill_density=20")
        all_layers.append(layers)
        box = grow(rg.bounds(layers[5:]), 0.4)
        panels.append(panel(rg.draw_top(layers[44], box, (320, 320)), label))
        shown.append([layers[44]])
    # Lightning: lower layer – the branches thin out downwards.
    lt = all_layers[5]
    box = grow(rg.bounds(lt[5:]), 0.4)
    panels.append(panel(rg.draw_top(lt[25], box, (320, 320)), "lightning, layer 26"))
    rows = [rg.stack(panels[:4], "h", gap=18), rg.stack(panels[4:], "h", gap=18)]
    grid = rg.stack(rows, gap=14)
    head = Image.new("RGB", (grid.width, 40), rg.BG)
    ImageDraw.Draw(head).text((grid.width / 2, 20), "30 × 30 mm block, 20 % infill, layer 45 of 60",
                              fill=rg.DIM, font=rg.font(20), anchor="mm")
    save(pad(rg.stack([head, grid, roles_legend(shown, grid.width, cols=3)], gap=6)), "infill-patterns.png")


def thin_walls(job):
    off = job.slice("wedge_off", "wedge", "detect_thin_wall=false", "gap_fill=false")
    on = job.slice("wedge", "wedge")
    full = rg.bounds(on[2:], {"External perimeter"})
    # The narrow half of the wedge, where the interesting things happen.
    box = ((full[0] + full[2]) / 2 - 2, full[1] - 0.6, full[2] + 0.8, full[3] + 0.6)
    n = 14
    a = panel(rg.draw_top(off[n], box, (1300, 190)), "Thin walls and gap fill off",
              "the narrow end and the gaps between the walls are left empty")
    b = panel(rg.draw_top(on[n], box, (1300, 190)), "Thin walls and gap fill on (default)",
              "variable-width lines follow the middle of the narrow areas")
    widths = [s[5] for s in on[n].segs]
    lo, hi = min(widths), max(widths)
    c = panel(rg.draw_top(on[n], box, (1300, 190), colour=lambda s: rg.gradient((s[5] - lo) / (hi - lo))),
              "Coloured by line width")
    bar = rg.gradient_bar(1300, lo, hi, "mm", "Line width", fmt="{:.2f}")
    save(pad(rg.stack([a, b, roles_legend([[off[n], on[n]]], 1300, cols=5), c, bar], gap=8)), "thin-walls.png")


def brick_section(layers, upto=15):
    """Vertical cross-section through the wall of wall.stl, layers 2..upto+1 (outside on the left)."""
    bx = rg.bounds(layers, {"External perimeter"})
    cx = (bx[0] + bx[2]) / 2
    sec = rg.section(layers[1:upto + 1], "x", cx)
    y0 = bx[1] - 0.3
    u0, u1, z0, z1 = y0, y0 + 4.4, layers[1].z - layers[1].h - 0.1, layers[15].z + 0.1
    W, H, ss = 620, 520, 3
    k = min(W / (u1 - u0), H / (z1 - z0)) * ss
    im = Image.new("RGB", (W * ss, H * ss), rg.BG)
    d = ImageDraw.Draw(im)
    for u, z, h, w, role in sec:
        if u < u0 or u > u1:
            continue
        x_a, x_b = (u - w / 2 - u0) * k, (u + w / 2 - u0) * k
        y_a, y_b = (z1 - z) * k, (z1 - z + h) * k
        c = rg.hex_rgb(rg.ROLE_COLOURS.get(role, "#888888"))
        d.rounded_rectangle([x_a + 1.5 * ss, y_a + 1.5 * ss, x_b - 1.5 * ss, y_b - 1.5 * ss],
                            radius=(y_b - y_a) / 2.2, fill=c)
    return im.resize((W, H), Image.LANCZOS)


BRICK = (("brick_off", ["brick_layers=false"], "Regular walls", "3 walls on every layer"),
         ("brick_on", ["brick_layers=true"], "Brick layers", "3 walls alternate with 2 wider ones"))


def brick_legend(width=1000):
    return rg.legend([("Outer wall", rg.hex_rgb(rg.ROLE_COLOURS["External perimeter"])),
                      ("Inner wall", rg.hex_rgb(rg.ROLE_COLOURS["Perimeter"])),
                      ("Sparse infill", rg.hex_rgb(rg.ROLE_COLOURS["Internal infill"])),
                      ("Solid infill", rg.hex_rgb(rg.ROLE_COLOURS["Solid infill"]))], width, cols=4)


def brick(job):
    imgs = []
    for name, sets, title, sub in BRICK:
        layers = job.slice(name, "wall", "wall_loops=3", *sets)
        imgs.append(panel(brick_section(layers), title, sub))
    row = rg.stack(imgs, "h", gap=40)
    note = Image.new("RGB", (row.width, 36), rg.BG)
    ImageDraw.Draw(note).text((row.width / 2, 18), "Vertical cross-section through a wall (outside on the left), "
                              "layers 2–16", fill=rg.DIM, font=rg.font(19), anchor="mm")
    save(pad(rg.stack([row, note, brick_legend()], gap=4)), "brick-layers.png")


def supports(job):
    imgs, all_layers = [], []
    for name, typ, title in (("sup_normal", "normal", "Normal supports"), ("sup_tree", "tree", "Tree supports")):
        layers = job.slice(name, "mushroom", "enable_support=true", f"support_type={typ}")
        all_layers.append(layers)
        cut = [l for l in layers if l.z <= 14.01]
        box = rg.bounds(layers)
        imgs.append(panel(rg.draw_oblique(cut, (660, 560), el=28, box=box), title,
                          "cut at the underside of the cap"))
    row = rg.stack(imgs, "h", gap=20)
    save(pad(rg.stack([row, roles_legend([[l for l in L if l.z <= 14.01] for L in all_layers], row.width,
                                         cols=4)], gap=4)), "supports.png")


def adaptive_side(layers, lo, hi, z_max=None):
    """Side view of the dome's layers (up to z_max), coloured by layer height."""
    W, H, ss = 640, 360, 3
    bx = rg.bounds(layers, {"External perimeter"})
    u0, u1 = bx[0] - 1, bx[2] + 1
    z1 = layers[-1].z + 0.5
    k = min(W / (u1 - u0), H / (z1 + 0.5)) * ss
    im = Image.new("RGB", (W * ss, H * ss), rg.BG)
    d = ImageDraw.Draw(im)
    for l in layers:
        if z_max is not None and l.z > z_max + 1e-6:
            break
        xs = [p for s in l.segs if s[4] == "External perimeter" for p in (s[0], s[2])]
        if not xs:
            continue
        xa, xb = (min(xs) - u0) * k, (max(xs) - u0) * k
        ya, yb = (z1 - l.z) * k, (z1 - l.z + l.h) * k
        d.rectangle([xa, ya, xb, yb], fill=rg.gradient((l.h - lo) / (hi - lo)))
        d.line([(xa, yb), (xb, yb)], fill=rg.BG, width=max(1, ss))
    return im.resize((W, H), Image.LANCZOS)


def adaptive_slices(job):
    fixed = job.slice("dome_fixed", "dome")
    adap = job.slice("dome_adaptive", "dome", "adaptive_layer_height=true")
    hs = [l.h for l in fixed[1:] + adap[1:]]
    return fixed, adap, min(hs), max(hs)


def adaptive(job):
    fixed, adap, lo, hi = adaptive_slices(job)
    imgs = []
    for layers, title in ((fixed, "Fixed 0.2 mm layers"), (adap, "Adaptive layer height")):
        imgs.append(panel(adaptive_side(layers, lo, hi), title, f"{len(layers)} layers"))
    row = rg.stack(imgs, "h", gap=20)
    bar = rg.gradient_bar(row.width, lo, hi, "mm", "Layer height (side view of a 40 mm dome)", fmt="{:.2f}")
    save(pad(rg.stack([row, bar], gap=6)), "adaptive-layers.png")


def calibration(job):
    specs = [("temperature", 190, 230, 5, "Temperature tower", "190–230 °C, step 5"),
             ("flow", 0.9, 1.05, 0.025, "Flow", "0.9–1.05, step 0.025"),
             ("pa", 0, 0.1, 0.01, "Pressure advance", "0–0.1, step 0.01"),
             ("retraction", 0.2, 1.6, 0.2, "Retraction", "0.2–1.6 mm, step 0.2")]
    panels = []
    for kind, a, b, st, title, sub in specs:
        tris = rm.on_bed(rm.load_stl(job.calib(kind, a, b, st)))
        im, _ = rm.render(tris, (330, 420))
        panels.append(panel(im, title, sub))
    save(pad(rg.stack(panels, "h", gap=12)), "calibration-tests.png")


def wizards(job):
    def load(name, dx=0.0, dy=0.0):
        return rm.translate(rm.on_bed(rm.load_stl(os.path.join(job.models, name + ".stl"))), dx, dy, 0)

    scenes = [
        ("Dimensions and holes", "60 × 12 × 20 mm bars, Ø6/10/15 holes",
         load("wizard_bar_x", 0, -20) + load("wizard_bar_y", 44, 0) + load("wizard_hole_6", -22, 6)
         + load("wizard_hole_10", -2, 6) + load("wizard_hole_15", 22, 6)),
        ("Horizontal holes", "Ø6/10/14 holes along Y",
         load("wizard_hhole_6", -24, 0) + load("wizard_hhole_10", -2, 0) + load("wizard_hhole_14", 24, 0)),
        ("Elephant foot", "20 × 20 × 10 mm cube", load("wizard_foot")),
        ("Flow from wall", "30 × 30 × 15 mm open box", load("wizard_wall")),
    ]
    panels = []
    for title, sub, tris in scenes:
        im, _ = rm.render(tris, (330, 330), colour=(90, 170, 230))
        panels.append(panel(im, title, sub))
    save(pad(rg.stack(panels, "h", gap=12)), "calibration-wizards.png")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--cli", required=True, help="path to the plyline-cli binary (or slicer-cli in older builds)")
    ap.add_argument("--work", default=None, help="working directory for STL and G-code files")
    a = ap.parse_args()
    if not os.path.isdir("profiles"):
        sys.exit("run from the repository root (profiles/ not found)")
    work = a.work or tempfile.mkdtemp(prefix="slicer-docs-")
    os.makedirs(OUT, exist_ok=True)
    models.main(os.path.join(work, "models"))
    job = Job(os.path.abspath(a.cli), work)
    part = hero(job)
    feature_types(part)
    preview_speed(part)
    infill(job)
    thin_walls(job)
    brick(job)
    supports(job)
    adaptive(job)
    calibration(job)
    wizards(job)


if __name__ == "__main__":
    main()
