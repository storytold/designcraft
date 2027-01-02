# Contributing to DesignCraft

Before starting a change, read [AGENTS.md](AGENTS.md) for the clean-room, asset, architecture and
verification rules. These apply to human and agent contributions.

This guide covers only how to coordinate work. [AGENTS.md](AGENTS.md) is the authoritative source for
the rules it describes; this file links to them instead of repeating them, so the two cannot drift apart.

## Check existing work

Before starting work and again just before opening a PR, search open and closed
[issues](https://github.com/storytold/designcraft/issues) and
[pull requests](https://github.com/storytold/designcraft/pulls) for the problem. Read the issue
comments and linked PRs, and check recent commits on `main` in the affected files. If an open PR
covers the change, coordinate there before starting overlapping work.

## Make your scope visible

To claim an issue, comment on it with the part you plan to work on. An open PR also counts as a
claim if it says `Fixes #N` or `Part of #N`, where `N` is the issue number. A link alone is not a
claim. Keep the scope up to date and comment on the issue if you stop working on it. See
[standards/claims.md](https://github.com/storytold/craft-contrib/blob/main/standards/claims.md).

Link the related issue from the PR, if there is one, and explain the resulting behavior and
verification. Mark the draft ready for review when the change is complete and the quality gates in
[AGENTS.md](AGENTS.md) pass.
