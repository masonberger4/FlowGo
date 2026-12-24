# Large layouts: limits, speed and what a page keeps (page_data.rs)

- Fixed limits: 500 items on a page, 64 layers in a plot, 7,200 points a side (flowgo-layout model.rs), 30,000 pixels a side of an image. make_layout stops at 96 plots and 12 layers.
- A page's samples are read and its layers counted on up to 8 threads (`Session::page_data`), fewer when the samples are so large that the threads could not share the memory limit (200 bytes an event and thread, an estimate). A batch makes the pages of a few samples at once.
- What the last page was made of is kept in the session (up to 64 MiB of counts), so moving a plot counts nothing. It is let go when a step changes anything but a layout (`Open::data_state`), and a sample whose file has another size or time of change is read again. Trap: a new kind of journal object that changes no data still lets it go, which only costs time; data kept outside the journal would need its own check.
- Trap: threads that work for a command must run in `in_workspace` (`spread_out` does it), or they could read another workspace opened meanwhile.
- `Open::plate_of` lists each plate once per workspace state. Before, every sample drawn looked through all samples twice, so a page took six times as long in a workspace of 400 plates as in one of ten.

## Measured
4-core cloud computer, 2 GiB memory limit, A8 plates of about 8,000 events a sample, picture for the screen. First: nothing kept, but the columns already in the event cache. Edit: the page again after a change of the layout.

| Page | Before: first, edit | Now: first, edit |
|---|---|---|
| 96 plots | 1.4 s, 0.6 s | 0.4 s, 0.1 s |
| 400 plots | 5.3 s, 3.3 s | 1.4 s, 0.5 s |
| 100 overlays of 64 layers | 11 s, 11 s | 2.5 s, 0.7 s |
| 500 overlays of 64 layers, the most a page holds | not measured | 5.4 s, 3.4 s |

The container's speed varies: the same runs took up to 1.7 times as long an hour earlier. Compare only runs made one after the other.

- One page for each of 798 samples: PDF 14 s, PowerPoint 22 s (34 s before). For 7,182 samples (90 plates): PDF 210 s, 268 MB, inside the memory limit.
- 10 pages of 10 overlays of 8 samples at 300 dpi: 1.7 s with 1M events a sample (5.9 s before), 21 s with 10M.
- The largest page (500 plots, a picture of 14,400 pixels a side) opens in Chromium in 3.3 s. Not tried in the Windows app.
- Nothing crashed. What grows without a limit is the workspace itself: 31,920 samples (400 plates) take 13 s to open and 2.6 GB of memory, 3.4 GB at the peak, outside the memory limit. Every edit of a layout answers with all layouts.
