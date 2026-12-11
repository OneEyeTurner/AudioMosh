# AudioMosh proof galleries

Written by the `proof` job of `.github/workflows/ci.yml`; see `docs/releasing.md`. Do not commit here.
Each push replaces this branch with one commit. `pr-<N>/<sha>/` holds the newest gallery of each open PR,
`main/<sha>/` the last 3 of main and those open PRs compare against, and `main/LATEST` names main's newest. Each such folder has `proof.json`.
Every other folder keeps only the images a PR body links, so they outlive later pushes and the merge.
For 48 hours after a PR closes, its folder also keeps the shots its show block names.
`pr-<N>/KEPT` lists what a closed PR's body links.
