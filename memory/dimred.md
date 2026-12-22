# High-dimensional engines (flowgo-dimred, flowgo-cluster)

## t-SNE (PR 49)
- Barnes-Hut t-SNE with opt-SNE stopping (FlowJo's default), exact KNN by vantage-point tree. `flowgo_dimred::tsne(values, dims, &TsneSettings, progress callback)` and `downsample(n, target, seed)`. Defaults: 1000 iterations, perplexity 30, learning rate n/12 with minimum 200, exaggeration 12 up to 250 iterations, theta 0.5. The same seed gives the same map for any thread count. Input must be transformed and compensated. TSNE_X and TSNE_Y are FlowJo's names, from its tSNE documentation page.
- Measured (4 cores, synthetic 10-parameter data): 50,000 events, 501 iterations, about 44 s. Not built: ANNOY approximate KNN, FFT gradients.

## UMAP (PR 52)
- umap.rs, fuzzy.rs (fuzzy graph, a/b curve fit), spectral.rs (spectral start). Follows umap-learn. FlowJo's defaults: Euclidean, 15 neighbours counting the event itself, minimum distance 0.5, 2 components (from a Clambey lab blog review of the FlowJo UMAP plugin). Others are umap-learn's: spread 1, learning rate 1, 5 negative samples, 500 epochs up to 10,000 events and 200 above.
- Layout passes run on one thread, so a seed gives the same map at any thread count.
- Measured (4 cores, synthetic, 10 parameters): 100,000 events in about 41 s. Unverified: the output names UMAP_1 and UMAP_2. Not built: Manhattan distance, which FlowJo 11 offers. FlowJo 11's UMAP page lists its settings without defaults.

## FlowSOM (PR 50, crates/flowgo-cluster)
- `Som::train`, map, map_into (R FlowSOM's algorithm and defaults); metacluster (ConsensusClusterPlus-style consensus, average linkage, 100 rounds of 90%); minimal_spanning_tree; `FlowSom::run`. Seeded own RNG, so results repeat exactly but match R in kind, not node for node; cancel by AtomicBool.
- FlowSOM's default radius for a 10x10 grid is 6 (0.67 quantile of Chebyshev grid distances).
- Measured (release, 4 cores): 1,000,000 events x 10 parameters at defaults took 7.8 s.
