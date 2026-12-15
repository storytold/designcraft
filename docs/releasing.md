# Releasing

A release manager pushes `main` to the `release` branch. The release workflow adds one merge
commit per release, `Release: DesignCraft vX.Y.Z (main <sha>)`, tags it `vX.Y.Z` and creates a
draft GitHub release with generated notes. A person writes the final notes and publishes the draft.

## Release notes

`cargo xtask release-notes` drafts the notes from the pull requests merged since the previous
stable release. It only reads from GitHub and needs an authenticated `gh` (`gh auth status`).

1. After the workflow has created the draft, run
   `cargo xtask release-notes --to <tag or main commit> --out notes.md`.
   `--from` defaults to the newest stable tag. A release tag or branch resolves to the main commit it
   was cut from.
2. Read `notes.md` and edit it: trim the highlights, move misclassified lines, and remove anything
   that is not user-facing. Pull requests are sorted by title and label into New features, Fixes,
   Other changes and a collapsed Maintenance list. The Fixed issues list lets reporters find their
   issue number.
3. Set the notes and publish the draft:
   `gh release edit vX.Y.Z --notes-file notes.md`, then publish the release on GitHub.

Highlights are the bullets added to `ROADMAP.md` in the range. Integration batch pull requests
and reverted pull requests with their reverts are left out.
