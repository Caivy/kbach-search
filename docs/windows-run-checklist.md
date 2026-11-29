# Windows run checklist

This is a preview. Record failures alongside `%LOCALAPPDATA%\kbach-search\logs\launcher.log`.

1. Unzip the complete archive and run `kbach-search.exe`. Expect a launcher and tray icon without a console.
2. In the tray, use Open, Settings, Reindex and Quit. Expect the corresponding action.
3. Press Ctrl twice within 350 ms. Expect the launcher to toggle. Holding Ctrl or typing another key must not summon it. Esc and focus loss should hide it.
4. On first run, choose drives or Add a folder, then Start indexing. Expect no indexing before that choice; fixed drives should be preselected.
5. Watch filename, text and meaning progress in the footer. Search during indexing; expect completed stages to become searchable.
6. Check the device label against your GPU's name. Turn off Use GPU for meaning search and reindex; expect “Meaning search on CPU”.
7. Type a filename query. Expect keyword results in less than 0.1 seconds.
8. Type a Khmer query. Expect correctly shaped Khmer and a matching Khmer filename.
9. Pause for 350 ms on a meaning query. Expect Meaning rows, preserving the selected file when rows merge.
10. Use Up/Down, Enter and Ctrl+1…5. Expect the selected/numbered file to Open.
11. Use Ctrl+Enter. Expect Explorer with the file selected. Use Ctrl+C and paste elsewhere; expect the full path.
12. Use Ctrl+O and choose a folder. Expect it in search locations. Remove it in Settings; expect its results excluded.
13. Edit excluded folders, reindex and confirm their files do not appear.
14. Toggle Start with Windows. Verify the HKCU Run entry and behavior after sign-in; toggle it off again.
15. Start the executable a second time. Expect the existing launcher to appear and only one tray icon.
16. Test light/dark themes, an installed MiSans font, bundled fonts, and `SLINT_BACKEND=winit-software` fallback.
17. On multiple monitors, summon from each monitor. Expect centering, rounded corners, shadow, and always-on-top behavior while shown.

See `docs/verification/phase-c.md` for known gaps before treating an unchecked item as implemented.
