---
title: Why did older Undo steps disappear?
description: DesignCraft keeps up to 512 MiB of estimated document history for Undo across all open documents, and releases the oldest steps beyond that.
order: 40
---

Undo keeps a fixed amount of history, shared by every open document. When you edit a long book and the history grows past it, DesignCraft releases the oldest Undo steps. This can include steps of another open document. The status bar then says **Older Undo steps were released to keep memory in check**. It says this once per session, not at every key.

## What the limit is

- The limit is 512 MiB of estimated document history. It is one budget for all open documents together, not one per document.
- It counts the text each Undo and Redo step keeps alive, which is where long stories use the most memory. Every edit keeps a copy of the story it changed, so in a book-length story each step is large and fewer steps fit.
- Each document also keeps at most 1000 Undo steps, however small they are.
- When the history is over the budget, DesignCraft releases the oldest Undo step of the document that has the most Undo history and more than one Undo step, and repeats until it fits. Redo steps count toward the budget, but they do not decide which document loses a step.
- The newest Undo step of a document is never released.

## What the limit is not

- It is not a limit on how much memory DesignCraft uses. The 512 MiB is an estimate of story history only. The documents themselves, images, fonts and the rest of the app use memory on top of it.

## What you can do

1. Close documents you are not using, to leave more of the budget to the one you are editing.
