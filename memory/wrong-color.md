# A stain whose controls have the wrong colour gets no row: known dyes, emission maximum, brighter wells

- Engine: `flowgo_comp::dyes` (the dyes, `Dye::named`, `Dye::misfit`), `quality::of_right_colour` (around both kinds of pooling), `quality::candidates` (brighter samples). App: `wrong_colors` in `comp.rs`; `wrong_color` in the reply of comp.run and in the stored quality; `refused_for_wrong_color` for an assistant.
- The case: controls too dim to show PE agree on what else differs from the unstained cells, their glow or a live/dead dye. The row was only graded weak or poor, and the stain's values were 2 to 47 times too high.

## How it works
- The name of the stain must hold one known dye. Two dyes, an unknown tandem ("PE-Vio 770") or no dye: not judged.
- The file must say what light the detectors collect: `$PnL` and `$PnF` as the BD FACSDiscover A8 writes them, or a wavelength in the name, "B5 (575)-A". The ZE5 writes other things there (`$PnL` "100", `$PnF` "D2R"), so its files are not judged.
- A row fits when a detector within 45 nm of the dye's emission maximum, under a laser that excites it, has at least 0.9 of the light of the strongest one. If not, the controls that do not fit are set aside and all is sorted again, because one of the others may be right. A stain without a fitting control gets no row, and the matrix is built without it. With no stain left nothing is built.
- A plate whose rows fit is sorted once, as before.
- Brighter samples: those the matrix is for, each read as a control of that dye; weak or better, and of the right colour. Whether they carry another stain too cannot be seen, so a person must confirm them. This look adds a few seconds, only when a stain was refused.

## Why the raw signature is judged, glow included
A row of glow with a little PE in it does tell PE from the rest once the glow has its own rows: beyond them its shape is right (dyed-controls.md). But values are counted in the light of the row's strongest detector, here the glow's, so they come out too high by one factor. On two private plates such rows had 0.74 and 0.81 of the peak in the PE detector and gave values 2.3 and 2.2 times those from bright controls. A limit of 0.5, or judging without the glow, let both through.

## Checked
- Private set, plates 1 to 8, PE and a live/dead dye, controls picked without looking at brightness: two plates now give no PE and name wells. With those wells as controls the values are within 1% of those from the brightest wells. On a third plate the row is now made from a control of the right colour, 0.98 times instead of 47. The other five, and all eight with bright controls: matrix, grades and notes unchanged.
- The limits were set on these same plates and on PE only. Not checked on real files: any other dye, a panel of several stains.
- Emission maxima: BD Biosciences "Lasers and dyes" (https://www.bdbiosciences.com/en-at/learn/applications/multicolor-flow-cytometry/lasers-and-dyes), BioLegend "Fluorophore guide" (Zombie dyes, PE-Fire and others), Thermo Fisher's LIVE/DEAD Fixable protocol page, and Cytek's fluorochrome guide for eFluor dyes, PE-Cy5.5 and PerCP-eFluor 710 (peak channel). The lasers that excite each dye besides its main one were filled in generously from general knowledge, so that a doubt does not refuse a stain.

## Not built
- Dyes missing from the list: PI, 7-AAD, DAPI, fluorescent proteins, CellTrace, Super Bright, Vio dyes, Qdots. Adding one is a line in `DYES`, with a source.
- A check by the stain names the instrument gives its detectors, for files without wavelengths.
- A way to say "use it anyway". Giving the stain a name without the dye does it.
