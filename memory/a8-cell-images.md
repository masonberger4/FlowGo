# A8 cell image TIFFs, in a folder or a zip (crates/flowgo-image; gallery in the app)

- One TIFF per event: classic little-endian, 6 pages, one per imaging channel, each 104 by 77, 32-bit float, uncompressed, one strip, each strip followed by its directory. The channel name is the PageName tag (285), in the order light loss, FSC, SSC, then the three fluorescence imaging channels, which are named by filter ("Imaging_BP/534/46/LP/505"), not by marker. Pixel values are small floats and can be negative.
- No event id or sample is inside the file. The link to an event is the file name: sample name, underscore, 8-digit event number. The resolution tags give pixel shape only.
- Size: about 194 KB per event, so about 19 GB per 100,000 events.
- Reader: `EventImage::open` reads the page directories only; read_channel reads one channel as f32; EventImageName takes the sample and event number from the file name; `Pixels::min_max` and to_gray8 are for display. It reads either byte order, u8, u16 and f32, and multi-strip pages; it refuses compression, tiles, color and BigTIFF.
- Private check: `FLOWGO_IMAGE_SAMPLE=<file or folder> cargo test -p flowgo-image --test private_sample -- --nocapture`.

## Gallery in the app
- crates/flowgo-app/src/images.rs, commands images.list and images.read; interface app/src/ui/cells/, state/cellImages.ts. Finding and opening the files is image_files.rs, for a folder and a zip alike: `find`, then `of_sample`, then a `reader` per worker. The argument is named `folder` for both.
- The extractor puts every 10,000 events in a subfolder of their own, `00000000`, `00010000` (A8 guide p350), so the user picks the folder above them. In a folder only those numbered subfolders are searched, so that picking a drive does not walk all of it; in a zip every depth is.
- Images belong to a sample by FCS name stem or the part that ends it, or the folder's only sample. Row r = image r+first. first is read from the folder when it can be (image 0 present means 0; an image numbered event_count means 1); otherwise 1 is assumed and shown on screen, and the user can switch it.
- Zip: read in place with a reader of our own (crates/flowgo-image/src/zip.rs), not the `zip` crate, to keep 24 bytes per image and no names. On a made-up 4.9 GB archive of 100,000 files (Linux, SSD, stored, already in the disk cache) the listing took 0.02 s and the process peaked at 6 MB. Deflate64, passwords and split archives are refused by name. Every checksum is compared. Not tried: a zip made by Windows Explorer, or a real extractor export. A zip over 4 GB from macOS may lack the 64-bit records and is then refused.
- A sample name in two places of one zip (two plates that both hold Sample_001) is refused, because nothing says which recording the FCS file is.
- Trap: the `zip` crate's `large_file` writes a stale 64-bit record before the right one; `widen` in zip.rs reads on for it.
- Open: whether A8 image numbers start at 0 or 1 (measuring works it out from the file where it can: a8-cell-measures.md), and which FCS image parameters match which page.
- Lesson: in a hand-built TIFF, an ASCII tag of 4 bytes or fewer (for example "FSC\0") is stored inside the directory entry, not at an offset.
