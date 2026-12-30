# Spelling

DesignCraft checks spelling with the suite's shared proofing engine,
[`craft-proof`](https://github.com/storytold/craft-libs/tree/main/crates/proof).

## What is checked

Each run of text is checked in its own language, with that language's dictionary, plus the
document's user dictionary. **[No Language]** text is not checked. A language with no dictionary
available is not checked either: its words get no marks, which doesn't mean they are correct.

- **Edit > Spelling > Dynamic Spelling** underlines misspelled words as you type. A story is checked
  again only when its text or styles change, or after Add to Dictionary or Ignore All.
- **Right-clicking a misspelled word** while typing (with the caret in it, or with exactly that word
  selected) opens the menu with up to six suggestions, then **Ignore All** and **Add to Dictionary**.
  A word with nothing close in the dictionary shows **No Suggestions**. In text whose language has
  no dictionary, the menu says that spelling there is not checked. This works whether Dynamic
  Spelling is on or off.
- **Add to Dictionary** adds the word to the document's user dictionary, which is saved with the
  document. **Ignore All** ignores the word everywhere until the app closes; it isn't saved.

## Word lists in the document

A document keeps two word lists, both for all languages and saved with it:

- **Added words** are spelled correctly. Each word of a hyphenation exception counts as added too.
- **Removed words** are misspelled even when the language's dictionary knows them, and never appear
  among suggestions.

A word is in one list at most: adding it to one takes it out of the other. The document's lists
decide before the user dictionaries and the language's dictionary.

## Hyphenation exceptions

Edit > Spelling > User Dictionary lists the document's hyphenation exceptions. An entry marks
where its word may break:

| Entry | Means |
|---|---|
| `ex~am~ple` | Breaks only at the tildes |
| `ex~~am~ple` | `~` is the best break, `~~` a second choice, `~~~` poor but acceptable |
| `~example`, or `example` with no tilde | Never hyphenated |
| `a\~b~c` | `\~` is a tilde that is part of the word, never a break |

Exception breaks obey the paragraph's hyphenation limits (shortest word, letters after the first
and before the last, capitalised words). **Hyphenate** in that dialog fills the word with the
breaks composition would use without exceptions.

**Compose Using** (Preferences > Dictionary) picks the exceptions that compose the document:
the document's list or both lists (the default), where the document's entry for a word wins.
This build loads no user dictionaries, so the user dictionaries' list alone (`composeUsing:
"userDictionary"` through `document.preferences`) is offered in Preferences only to a document
that already uses it.

IDML keeps neither word list, the hyphenation exceptions nor Compose Using: saving as IDML asks
first when the document has removed words, exceptions, or Compose Using other than both lists
(`file.idmlLosses`).

## Dictionaries

| Language | Source |
|---|---|
| English | A Hunspell pair for that English in the `dictionaries` folder (below), else the Language data when a build embeds it (`CRAFT_I18N_DIR`), else an installed system Hunspell dictionary, else the Moby word list built into `craft-proof` |
| French and others | A Hunspell dictionary (`.aff` and `.dic`), found as below |

Hunspell dictionaries are looked for in this order:

1. The `dictionaries` folder in DesignCraft's settings folder. DesignCraft doesn't create it; add
   the folder and put the `.aff` and `.dic` files in it (for example `fr_FR.aff` and `fr_FR.dic`).
   It isn't read when `DESIGNCRAFT_NO_PREFS` is set. A Nightly build uses its own settings folder.
2. The other places `craft-proof` documents, including the system's Hunspell and LibreOffice
   dictionaries.

Dictionaries are found when DesignCraft starts: a dictionary added while it runs is read after a
restart. The web build has no dictionaries folder and reads no system dictionaries: only English is checked
there. Hyphenation doesn't use these dictionaries; it keeps its own patterns.

## Limits

- Text in tables, footnotes and endnotes is not checked.
- Generated text (a table of contents, an index, the endnote list) is left out, since a correction
  there would be lost when it is rebuilt.

## For automation

| Command | Does |
|---|---|
| `spelling.check {story?, suggestions?}` | Lists misspelled words with suggestions, their proofing language (`language`: `en`, `fr`) and the run's BCP-47 `tag`, the same `tag` the other two queries give |
| `spelling.at {story, at}` | The language of the word at a byte offset (else of the character there), whether it is checked, and the misspelling there, if any |
| `spelling.status {}` | The languages the document's text uses and whether each is checked |
| `spelling.change {story, start, end, to, word?}` | Replaces a word; a selection on it follows the new text. With `word`, refused when the text there differs |
| `spelling.addWord {word}` | Adds to the document's added words |
| `spelling.setWords {words, list?}` / `spelling.words {list?}` | Replaces or reads the document's `added` (default) or `removed` list |
| `hyphenation.addException {word}` | Adds a hyphenation exception; a word with no tilde is stored as `~word` |
| `dictionary.hyphenate {word, language?}` | The word with `~` at each break composition would use without exceptions, and the `source` of the breaks |
| `dictionary.mergeIntoDocument {}` | Copies the user dictionaries' words and exceptions into the document. The document's entries win, then the dictionaries in order (All Languages first, then the language keys alphabetically); within a dictionary, removed words beat added ones |
| `spelling.ignoreWord {word}` | Ignore All, for this app session, unless a word list of the document removes the word |
