# Pre-Part-5 LLVM IR snapshots

These nine `.ll` files were emitted by `fluxc build --emit-llvm` at commit
`33cffed` (before Part 5, commit `7f0d272`) for the matching workloads in
`benchmarks/flux/`. They let `benchmarks/ab_part5.py` reproduce the
old-vs-new codegen comparison in `benchmarks/results/part5_ab.json` without a
second compiler checkout. `poly` was added in Part 5, so it has no baseline IR.
