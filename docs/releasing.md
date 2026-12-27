# Releasing

Each stable release is one merge commit on the `release` branch,
`Release: DesignCraft vX.Y.Z (main <sha>)`: its first parent is the previous release, its second
the `main` commit the release was cut from. The release workflow builds it and creates a draft
GitHub release with generated notes. A release manager replaces the notes and publishes the
draft, which creates the tag `vX.Y.Z`.

## Release notes

`cargo xtask release-notes` drafts the notes from the pull requests merged since the previous
stable release. It only reads from GitHub and needs an authenticated `gh` (`gh auth status`).

1. After the workflow has created the draft, run
   `cargo xtask release-notes --to <release commit> --out notes.md`, with the `release` branch's
   commit (for example `upstream/release`). `--from` defaults to the newest stable tag. A release
   commit or tag stands for the `main` commit it was cut from; any other ref is used as it is.
2. Read `notes.md` and edit it: trim the highlights, move misclassified lines, and remove anything
   that is not user-facing. Pull requests are sorted by title and label into New features, Fixes,
   Other changes and a collapsed Maintenance list. The Fixed issues list lets reporters find their
   issue number.
3. Set the notes and publish the draft:
   `gh release edit vX.Y.Z --notes-file notes.md`, then publish the release on GitHub.

Highlights are the bullets added to `ROADMAP.md` in the range. Integration batch pull requests
and reverted pull requests with their reverts are left out.
