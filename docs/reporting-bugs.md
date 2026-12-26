# Reporting a model, slicing or G-code problem

[Open the report form](https://github.com/Plyline/Plyline-Slicer/issues/new?template=slicing.yml).
One problem per issue makes it easier to reproduce and verify a fix.
If the toolpath looks wrong, stop at Preview. You can report it without printing.

## What to attach

- **A screenshot** showing the problem, layer number, Z height and colour legend. If you already printed the part, add a photo from the same angle and mark the defect. For a dimensional error, include the expected and measured sizes in mm.
- **The G-code** exported from that exact slice, including any post-processing. Identify the first suspicious move or line if you can. If export failed, paste the exact error and say which step failed.
- **The saved 3MF project** with the affected plate and settings. For an import problem, include the original STL, OBJ, STEP or 3MF as well. If the problem occurs inside a model generator, give its name, input values and units.

## Public or private?

GitHub issues and their attachments are public. Attach a ZIP only when you can publish every file in it. Check comments, thumbnails, file paths, printer addresses, access codes and API keys. G-code can reveal the shape of the model, and a 3MF can contain other plates and profiles.

**Keep paid or restricted models out of the public issue.** If the licence or creator allows you to share privately with the maintainer, open a text-only issue first. Email the permitted files to [dowczarek@proton.me](mailto:dowczarek@proton.me) with a subject like `Plyline issue #123 – missing wall`. Include the issue link. Do not post a private download link in the issue.

If you cannot share the design even privately, use a small model you made yourself that shows the same problem, or send only permitted details and a redacted screenshot. Missing files are fine.

## Example report

*Illustrative example using an invented part and issue number.*

**[Slicing] Outer wall missing above the cable slot on layer 42**

**Setup**

Plyline 0.1.3 Alpha 1 on Windows 11 x64. Bambu Lab A1, 0.4 mm nozzle, PLA, 0.20 mm Standard, two walls, 15% gyroid infill. No post-processing.

**Steps**

1. Import `clip.stl` in millimetres. Keep the flat face down at 100% scale.
2. Select Gyroid, slice the plate and open Preview.
3. Choose Line type and compare layers 41–43 just above the cable slot.

**Expected**

The outer wall should run continuously around the slot on all three layers.

**Observed**

Layer 42 at Z 8.40 mm has a 3 mm gap at the left corner. Layers 41 and 43 look continuous. The gap also appears in the exported G-code. I reproduced it twice after reopening the project. I did not print the part.

**Attachments**

`clip.zip` contains my own `clip.stl`, `clip.3mf` and `clip.gcode`. In `layer-42.png` I circled the missing segment.
