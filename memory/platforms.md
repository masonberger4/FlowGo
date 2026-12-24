# Analysis platforms (crates/flowgo-platforms)

## Cell cycle (PR 48, 51)
- `cell_cycle::fit` with Watson (pragmatic) and Dean-Jett-Fox models; constraints g1_range, g2_range, g2_g1_ratio, equal_cv; own Levenberg-Marquardt in src/fit.rs. Both histogram platforms count their events with `Session::binned` (flowgo-app/src/binned.rs). App command platforms.cellcycle (histogram streamed a block at a time, 512 bins).
- Checked only on synthetic histograms: Dean-Jett-Fox within 1.5 points of the known shares; Watson within 3 to 6, reading S low by design. FlowJo's default settings (Watson, no constraints) are assumed.

## Proliferation (PR 53, 56)
- Histogram of log10 fluorescence; one normal peak per generation, each at ratio x the previous, one shared CV (in fluorescence; sd in decades = sqrt(ln(1+cv^2))/ln10). Generation 0, ratio and CV fixed or fitted; peak count set or auto (up to 16). Shape by Levenberg-Marquardt, counts by non-negative least squares, Poisson weights. Bounds: ratio 0.2 to 0.8, CV 0.005 to 2.0.
- Statistics per docs.flowjo.com (experiment-based-platforms/proliferation): Division, Proliferation, Expansion and Replication index and % divided; reproduces the docs' worked example exactly. Divisions weight by generation number i, not 2^i-1.
- Unverified: peak shape, fit weights and CV meaning. The docs' "typically 4-7%" peak CV suggests FlowJo's CV is on its display axis, not fluorescence.
- App command platforms.proliferation: defaults 256 bins, high end = parameter range / rescale, low end 5 decades below.

## Kinetics (PR 54, 56)
- `kinetics::curve(times, values, &Settings) -> Curve`; `Curve::range_stats(TimeRange)` gives FlowJo's eight range statistics (Start t, End t, Peak t, Peak, Mean Y, Slope, AUC, dt); helpers seconds(raw, $TIMESTEP) and event_time(n).
- Statistics: median (default), mean, geomean, percentile, % over threshold; threshold absolute or a percentile of a time range (FlowJo default 95th of the first range); smoothing by moving average or Gaussian.
- Choices where FlowJo's docs are silent: 256 bins; linear-interpolated percentiles; geomean over positive values only; empty bins are gaps; Gaussian sigma = half_width/2; range statistics on the smoothed curve over bins centred in the range; AUC by trapezoid.
- App command platforms.kinetics: time = parameter named "Time" x $TIMESTEP x cytometer rescale, in seconds; event number when there is no time parameter. Holds 16 bytes per event; up to 64 ranges per request. The first marked range is the threshold baseline.

## The math behind the numbers (`math.cellcycle`, `math.proliferation`, `math.kinetics`)
- Each takes the arguments of its `platforms.*` command plus `number` (and `generation`, `range` or `bin`), and works the analysis out again: nothing is kept between calls. The windows keep the arguments of the result they show (`analysis`), so a number opens with the settings it came from.
- The working is that of `cell_cycle::work` and `proliferation::work`, of which `fit` is the short form, and of `Curve::range_work`, `bin_work`, `smooth_work` and `threshold_work`.
- A fitted number has no formula. Its math gives the bins, the sum that was made small, where the search started, and that sum with the number 1% lower and higher.
- Moving a number alone holds the events of the proliferation peaks still, while the fit solves for them again at each try. At the best fit both give a sum that is no smaller.
- Dean-Jett-Fox's S events are the table of 48 slices; Watson's are what the peaks leave in the bins between the two means.
- Kinetics opens in three levels: a range, the points of the curve in it, the events of one point (with one more for a smoothed curve).
- Start t and End t are where the range was marked, so they have no math.

Not checked against FlowJo, and fits are not saved in the workspace or .wsp. Interface: app/src/ui/platforms/, app/src/ui/cellcycle/. Unbuilt: population comparison, index sort, time QC, FlowJo's "Auto-calculate" kinetics ranges.
