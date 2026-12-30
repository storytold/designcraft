---
title: Automate DesignCraft with scripts
description: Write DesignCraft commands in a text file and run them with designcraft-cli to set up pages, parent pages and images in one go.
order: 50
verified: 0.22.0
---

Write the commands in a text file, one per line, and run the file with `designcraft-cli script`. Almost everything you can do in DesignCraft's menus and panels is a command, and the [command reference](../reference/commands.md) lists the commands a script can run.

## What you need

`designcraft-cli` is the command-line program that comes with DesignCraft:

- Windows: `designcraft-cli.exe`, in DesignCraft's install folder next to `designcraft.exe`, usually `C:\Program Files\ArtCraft\DesignCraft`.
- macOS: inside the app, at `/Applications/DesignCraft.app/Contents/MacOS/designcraft-cli`.
- Linux: `designcraft-cli` in the deb, rpm and tar packages. In the Flatpak, run `flatpak run --command=designcraft-cli ai.storyteller.designcraft` instead.

Run it from a terminal: PowerShell or Terminal on Windows, Terminal on macOS and Linux. This page writes it as `designcraft-cli`. If the terminal can't find it, type its full path instead. In PowerShell, put the path in quotes after `&`:

```powershell
& "C:\Program Files\ArtCraft\DesignCraft\designcraft-cli.exe" script setup.dcs
```

## Write a script

A script is a plain text file, for example `setup.dcs`. Each line is a command id, a space, and the command's parameters in JSON:

```text
# Four single pages, 6 × 9 inches, and a text frame on the first one.
file.new {"width": 432, "height": 648, "pages": 4, "facingPages": false}
frame.create {"rect": [36, 36, 396, 200], "content": "text", "text": "Hello"}
```

- Lines that start with `#` are comments.
- Lengths and positions are in points: 72 pt is 1 inch, and 1 mm is about 2.83 pt.
- A position is measured from the top-left corner of the spread.

To find the command you need:

- `designcraft-cli commands parent` lists every command whose id, label, menu or parameters mention "parent".
- `designcraft-cli describe frame.create` shows the parameters of one command.
- The [command reference](../reference/commands.md) lists every command a script can run, with its parameters.

## Run a script

```sh
designcraft-cli script setup.dcs --save book.designcraft --export book.pdf
```

1. The script runs without opening the DesignCraft window.
2. When every command has worked, `--save` saves the document and `--export` exports it (PDF, PNG, JPG, IDML, EPUB or PPTX, from the file name). You can give `--export` more than once. PNG and JPG export the first page only.
3. If a command fails, the script stops there and nothing is saved. The output gives the reason (`error`) and which command failed (`failedIndex`). `failedIndex` counts commands from 0, and comments and blank lines don't count.

To change a document you already have, open it first with `--in`:

```sh
designcraft-cli script more.dcs --in book.designcraft --save book.designcraft
```

To watch the script work in the DesignCraft window:

1. Close DesignCraft, then start it from a terminal with a control port:
   - Windows (PowerShell): `& "C:\Program Files\ArtCraft\DesignCraft\designcraft.exe" --control 7979`
   - macOS: `/Applications/DesignCraft.app/Contents/MacOS/DesignCraft --control 7979`
   - Linux: `designcraft --control 7979`
2. In a second terminal, run the script with `--connect 7979`:

   ```sh
   designcraft-cli script setup.dcs --connect 7979
   ```

In the window:

- A failed command leaves the commands before it done. Use **Edit**, then **Undo**, to take them back.
- The window reads file paths from its own folder, not the terminal's, so give full paths.
- The script can also use the window's own commands, such as `app.save`. `designcraft-cli app --port 7979 COMMAND` runs one of them.

Nightly builds don't take `--control`. The control port has no password, so start DesignCraft this way only while you use it.

## Example: set up 200 pages with parent pages

This script makes a 200-page book of single pages. Parent A puts a running header on every page. Parent B, for chapter openers, gets a title frame and goes on pages 1, 41 and 81.

```text
# 200 single pages, 6 × 9 inches, half-inch margins.
file.new {"width": 432, "height": 648, "pages": 200, "facingPages": false, "margins": 36, "title": "My comic"}

# A new document starts with parent A on every page.
# Parent spreads are numbered from 0 in the order they were made: A is 0.
frame.create {"spread": {"kind": "parent", "index": 0}, "rect": [36, 12, 396, 30], "content": "text", "text": "My comic"}

# Parent B is spread 1 among the parents.
layout.parents.new {"prefix": "B", "name": "Chapter opener"}
frame.create {"spread": {"kind": "parent", "index": 1}, "rect": [36, 252, 396, 396], "content": "text", "text": "Chapter title"}

# Pages are numbered from 0 here: 0 is page 1, 40 is page 41.
layout.pages.applyParent {"pages": [0, 40, 80], "parent": "B"}
```

Run it and save the result:

```sh
designcraft-cli script setup.dcs --save comic.designcraft
```

To add more pages later, run `layout.pages.insert {"count": 20}`: new pages take the parent of the page before them.

## Example: place one image on each page

This script places three images, one per page, at the top-left corner and as wide as the page. With single pages, page 1 is spread 0, page 2 is spread 1, and so on.

```text
file.place {"path": "art/page-001.png", "spread": 0, "x": 0, "y": 0, "width": 432}
file.place {"path": "art/page-002.png", "spread": 1, "x": 0, "y": 0, "width": 432}
file.place {"path": "art/page-003.png", "spread": 2, "x": 0, "y": 0, "width": 432}
```

Run it on the document from the example above:

```sh
designcraft-cli script place.dcs --in comic.designcraft --save comic.designcraft --export comic.pdf
```

The images stay linked to their files. A path that doesn't start at the top of the disk is read from the folder the terminal is in.

For hundreds of images, let the terminal write the script. On macOS and Linux:

```sh
n=0
for f in art/*.png; do
  echo "file.place {\"path\": \"$f\", \"spread\": $n, \"x\": 0, \"y\": 0, \"width\": 432}"
  n=$((n + 1))
done > place.dcs
```

On Windows, in PowerShell:

```powershell
$n = 0
Get-ChildItem art\*.png | Sort-Object Name | ForEach-Object {
  $path = $_.FullName -replace '\\', '/'
  "file.place {""path"": ""$path"", ""spread"": $n, ""x"": 0, ""y"": 0, ""width"": 432}"
  $n++
} | Set-Content -Encoding utf8 place.dcs
```

## Let an AI assistant write or run scripts

AI assistants can write these scripts for you: point them at the [command reference](../reference/commands.md) and describe what you want. Assistants that support MCP, such as Claude, can also run the commands in DesignCraft directly. The [MCP server guide](https://github.com/storytold/designcraft/blob/main/docs/mcp.md) shows how to set that up.

## More detail

- [Driving DesignCraft from agents and scripts](https://github.com/storytold/designcraft/blob/main/docs/agents.md): the full script syntax, including passing one command's result to a later one.
- [Control protocol](https://github.com/storytold/designcraft/blob/main/docs/control-protocol.md): drive the open window from your own program over the control port.
