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

Dictionaries are found when DesignCraft starts. A dictionary installed with **Install** (below) is
read at once; one copied into the folder by hand is read after a restart. The web build has no
dictionaries folder and reads no system dictionaries: only English is checked there. Hyphenation
uses an installed `hyph_<locale>.dic` file for its language, and its own patterns otherwise.

## User dictionaries

User dictionaries are word lists kept in files in DesignCraft's settings folder. They apply to every
document, not to one. Edit > Spelling > User Dictionary and Preferences > Dictionary show them.

| File | Holds |
|---|---|
| `custom-dictionary.txt` | The default dictionary for All Languages (`*`): one added word a line |
| `custom-dictionary.<key>.txt` | The default dictionary for one language key, such as `fr` |
| `<stem>.removed.txt` | Next to each dictionary: words that are misspelled even when the language's dictionary knows them |
| `user-dictionaries.json` | Which dictionary files each language key lists, and their order; also the Merge setting |

A word with `~` is a hyphenation exception, written as in the document's list. A key's default file is
created when the first word is written to it. Other dictionaries are added with **New** (an empty
file) or **Add** (an existing text file, one word a line); Remove takes one out of the list and keeps
the file. A language keeps at least one dictionary. **Relink** points a listed dictionary at another
file and keeps its place; **Move Up** and **Move Down** change the order.

### Which dictionaries a word is checked in

A text run's language is a chain of keys, most specific first: `fr-ca`, then `fr`, then `*`. Every
dictionary of every key in the chain is used, in that order, then the language's dictionary. The
first listed dictionary that has an entry for a word decides, whether the entry adds or removes it.
The document's own word lists decide before all of them.

### States

Each listed dictionary has one state:

- **ok**: read, and written when words are added or removed.
- **missing**: the file isn't there. Its words aren't used. Relink it, Remove it, or put the file back; DesignCraft reads it again when a window comes to the front.
- **unreadable**: the file can't be read, or isn't a text file. Its words aren't used.
- **read-only**: the file can't be written. Its words are used, but not edited.
- **locked**: another DesignCraft session holds the file. Its words are used, but not edited.

A session locks each writable dictionary it loads with a `<file>.lock` file beside it, and never
breaks a lock held by another session. A session that ends removes its locks. A crashed session
leaves its lock behind. When no other DesignCraft is running, delete the `.lock` file named in the
message; the state returns to ok when the window comes to the front. Words other sessions saved are
read at the same time, so several sessions can share one folder, including a shared network folder.

A word is added to the first editable dictionary of the language's list, and taken off the other
list of that dictionary. Removing a word takes it off every dictionary of the key that has it, and is
refused when one of them can't be edited. Add to Dictionary in the text context menu writes the
user dictionary of the run's language when there is a settings folder, and the document's added
words otherwise.

### Merge User Dictionary into Document

With **Merge User Dictionary into Document** on (Preferences > Dictionary), Save, Save As and
Package first copy the user dictionaries' words and exceptions into the document, so a colleague
without them sees the same spelling and line breaks. A save that fails takes the copy back. The rule
for who wins is the one in `dictionary.mergeIntoDocument` below.

When a document opens with hyphenation exceptions that differ from the user dictionaries', DesignCraft
asks which word list composes it: the document's, the user dictionaries', or both (the default, with the document's entries first). Cancel keeps both lists.

When the settings folder can't be used, user dictionaries are not available: Preferences says so,
the dictionary commands refuse, and words are added to the document's list instead. The web build
has no settings folder.

### Ignored words

**Ignore All** ignores a word for one language only: the same word stays misspelled in text of
another language until it is ignored there too. Ignored words last until the app closes and are
never saved. The Dictionary page lists a language's ignored words and takes each back.

## Installing dictionaries

**Install** in Preferences > Dictionary > Installed Dictionaries copies dictionary files into the
`dictionaries` folder of the settings folder, which it creates. It takes:

- a `.aff` and `.dic` pair with the same name; both are needed (spelling);
- `hyph_<locale>.dic` files (hyphenation);
- `.oxt` and `.zip` archives. Their `.aff`, `.dic` and `hyph_*.dic` entries are copied flat, by file name. A spelling file without its partner is left out, with a warning.

An archive may hold at most 64 entries and unpack to at most 256 MiB, and one file is at most 64 MiB;
an archive over a cap is refused whole. A file with the name of one already installed is refused
unless **Replace** is chosen. Installing changes line breaks and spelling marks in open documents, and
the page says so before it installs.

Installing and removing reload the dictionaries at once: spelling marks and line breaks change in
open documents without a restart. The list shows, for each language, which file or source checks
spelling and which hyphenates, and why an installed file can't be read. **Remove** deletes an
installed file and its `.aff` or `.dic` partner; a dictionary from a Language pack, the system or
the app can't be removed. English keeps its bundled hyphenation until a `hyph_en_*.dic` file is installed.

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
| `spelling.ignoreWord {word, language?}` | Ignore All for the language (default `*`, every language), for this app session, unless a word list of the document removes the word |
| `spelling.ignoredWords {language?}` | The words ignored for the language this session |
| `spelling.unignoreWord {word, language?}` | Takes a word back from the language's ignored words |
| `dictionary.list {language?}` | The user dictionaries of each language key (or one) in check order, each with `path`, `state`, `isDefault`, `error?`, `lockedSince?` and word counts; `available` is false without a settings folder |
| `dictionary.new {language, path}` | Creates an empty dictionary and appends it to the language's list |
| `dictionary.add {language, path}` | Appends an existing text dictionary file |
| `dictionary.remove {language, path}` | Takes a dictionary out of the list, keeping the file; refused for the language's default file |
| `dictionary.relink {language, path, to}` | Points a listed dictionary at another readable file, keeping its place |
| `dictionary.move {language, path, index}` | Moves a dictionary within the language's check order |
| `dictionary.settings {mergeIntoDocument?}` | Reads or sets Merge User Dictionary into Document |
| `dictionary.words {language?, dictionary?, list?}` | One dictionary's words, or the used dictionaries' words for the language; `list` is `added`, `removed` or `ignored` |
| `dictionary.addWord {word, language?, list?, dictionary?}` | Adds a word to the first editable dictionary (or to `dictionary`) and returns its path |
| `dictionary.removeWord {word, language?, list?, dictionary?}` | Takes a word off that list of every dictionary of the key that has it, or of `dictionary` |
| `dictionary.install {paths, replace?}` | Installs dictionary files or archives; returns the files installed with their kind and languages, and warnings |
| `dictionary.uninstall {file}` | Removes an installed dictionary file and its partner |
| `dictionary.installed {}` | Where each language's spelling and hyphenation come from, and any error |

The dictionary commands that read a file (`dictionary.add`, `dictionary.relink`, `dictionary.install`)
check it against the read roots, and `dictionary.new` checks the write roots, like other file commands.
