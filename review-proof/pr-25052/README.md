# PR #25052: software-rendered visual check

Two original 640×360 captures of the same view at render distance 32. Baseline: `dcb5252ee02b3891fcf3151ee43a3a77343b5ddf`; candidate: `d5c175751c9ebcac0425462a84f86d87161cb482`. Both downloaded original files are byte-identical (SHA-256 `ede9f2070cca8f1fec7c183548dc8644cd2998b96342c86f7edcb7c7d335cfe1`).

This is visual evidence for this one software-rendered view, not a GPU benchmark, FPS measurement, or proof of identical visuals for every camera path. The before/after CPU benchmark in the pull request measures a visibility pass, not whole-frame performance. This artifact branch is separate from the PR's implementation branch.
