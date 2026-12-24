# Measurements from A8 cell images: size, eccentricity, radial moment, intensity, diffusivity, correlation

- Math: crates/flowgo-image/src/measure.rs. Run: crates/flowgo-app/src/image_measure.rs, commands images.check, images.outline, images.measure. Interface: app/src/ui/cells/CellMeasure.tsx, state/cellMeasure.ts ("Measure…" in the cell images window).
- Results are stored as an embed.rs run (`"method": "images"`), so undo, `embed.list`, `embed.remove`, `embed.status` and `embed.cancel` serve them. Names start with "Image" ("Image Eccentricity (SSC)") so they are never taken for the A8's own. Events without an image are NaN.

## Which event an image belongs to
- A wrong start (0 or 1) would give every cell its neighbor's numbers with no sign of it. So up to 400 images are compared with the file's parameter of the same channel (`SSC (Imaging)-A` for the page "SSC (Imaging)") under both starts, by Spearman's correlation. Only the right one agrees, because neighbors are different cells. It needs 0.5, and 0.3 more than the other.
- Not settled: the run is refused (`numbering`) until the user picks 0 or 1. Neither above 0.2: a warning that the images may be another sample's.
- Tried on made-up images only. No A8 recording with both its images and its FCS file has been seen.

## Choices, all unverified against the A8's own values
- The guide (p111 to 113) defines each measurement in one line. It takes one Region of Analysis for all channels, tied to the imaging SSC gain (p118 to 123), and a separate Pixel Threshold per channel for Size.
- One outline per cell, from SSC (Imaging) unless changed. On the one A8 image measured, the fluorescence channels are noisy over the whole height of the laser beam, so they cannot give an outline.
- Outline: 3 by 3 mean, background (median of a 4 pixel border) taken off, one threshold per sample = 10 times the median border noise, patches under 12 pixels or a tenth of the largest dropped, holes filled. On that image 8 to 15 times gave one clean patch (1,040 to 896 pixels) and 6 let specks in.
- Size counts the pixels of the outline, once per cell. The A8's Size is per channel.
- Intensities are above the channel's own background; the guide does not say whether the A8 takes it off. Max is over the whole image, as in the guide.
- Moments are weighted by brightness. Long and short axis are standard deviations, in pixel heights. Pixels count as 1.2 times wider than tall, from the file's resolution tags; that image's eccentricity is 0.20 with it and 0.30 without.
- Correlation and Delta Center of Mass are made for fluorescence pairs only.

## Speed
One core takes 1.1 ms per cell for six channels (release build, one A8 image measured 2,000 times from memory). Reading the files comes on top and was not measured.

## Traps and what is not built
- The values live in the event cache. When it has dropped them they are measured again from the images, and if those are gone every statistic of a sample with a gate on them fails, with a message that says to put the images back or remove the measurements. Storing the values in the workspace file would fix that.
- `ImageMethod.made` makes each run's cache key its own, so measuring again after the images changed never gives back old values.
- Not built: math of one event's value (show-math.md), a run over several samples, an agent tool, and Size per channel.
