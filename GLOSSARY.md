# kbach

Local search over a person's own Khmer and English documents, as a CLI and as a Windows desktop launcher.

## Searching

**Query**:
The text the person types to find files.
_Avoid_: search term, keyword (keyword is a kind of match)

**Search location**:
A whole drive (such as `D:\`) or a single folder the person chose to make searchable; every document under it (office files, text, PDF, web pages and images), except in excluded folders, is a candidate result.
_Avoid_: indexed folder, library, root, source, corpus (corpus is only the test/demo sets)

**Excluded folder**:
A folder inside a search location whose files are never indexed, such as `C:\Windows`.
_Avoid_: ignore list, blacklist

**Passage**:
A piece of a file's text with its location (page, sheet row, table row), the unit that is matched and embedded.
_Avoid_: chunk (implementation term), snippet (a snippet is what is shown)

**Match source**:
Why a result was returned: its filename, its content (keyword), or its meaning (embedding).
_Avoid_: tier, hit type

**Meaning search**:
Finding files whose passages are close in meaning to the query, including across Khmer and English.
_Avoid_: semantic search, vector search, AI search

**Keyword search**:
Finding files whose filename or passage text contains the query, including inside Khmer words.
_Avoid_: lexical search, exact search

## Desktop app

**kbach-search**:
The Windows desktop app's name, used for its window, executable and settings folder.
_Avoid_: kbach app, kbach desktop

**Launcher**:
The single floating search window of the desktop app.
_Avoid_: main window, popup, palette

**Summon**:
Showing the launcher from anywhere by pressing Ctrl twice quickly.
_Avoid_: hotkey, activate, open (open means opening a result)

**Open (a result)**:
Handing the result's file to Windows to show it in its default program.
_Avoid_: launch, run
