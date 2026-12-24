# Automatic compensation (crates/flowgo-comp/src/auto.rs; PR 13)

- analyze, Control, Channels, AutoOptions, `Analysis::compensation`, `Analysis::spectral`. The user picks the control samples and their uses. Method and limits: the module doc.
- Check: `python tools/reference/autocomp_reference.py --synthetic FOLDER --slopes`, or `--control NAME=FILE.fcs` per control. `--slopes` needs scipy and scikit-learn. Made-up controls with known signatures come out within 0.003; FlowGo equals the numpy reference within 1e-9.
- Choice: signatures come from medians of stained and unstained events, using the brighter half of the stained events and unstained events matched on scatter. A control with under 2% of its events brighter than the unstained control is refused.
- Lesson: an isotype-control well is not a usable single-stain control. It is dim, so its signature carries autofluorescence.
- Open: no check on a true single-stain control set; FlowJo's wizard values are uncompared. Not built: a regression-based estimate for dim or broad stains; saturation handling by the A8 SaturatedChannels bit masks (today the whole event is dropped when the Saturated flag is set).
- Several controls of one stain, grades and the one-step unmix: unmix-plate.md. `Analysis::stains` still gives one row per control; the app builds from `quality::pool`.
- Screen for picking controls: comp-screen.md.
