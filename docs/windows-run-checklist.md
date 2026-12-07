# Windows run checklist

This is a preview. Record failures alongside `%LOCALAPPDATA%\kbach-search\logs\launcher.log`.

1. Unzip the complete archive and run `kbach-search.exe`. Expect a launcher and tray icon without a console.
2. In the tray, use Open, Settings, Reindex and Quit. Expect the corresponding action.
3. Press Ctrl twice within 350 ms. Expect the launcher to toggle. Holding Ctrl or typing another key must not summon it. Esc and focus loss should hide it.
4. On first run, expect the welcome window. Get started lists Documents, Desktop and Downloads picked, and each drive not picked; Another folder adds a folder. Continue starts indexing and shows the files read. Press Ctrl twice; expect both keycaps to light and the launcher to stay closed. Expect no indexing before Continue.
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

Phase C follow-up checks:

- Normal startup must show the launcher; `kbach-search.exe --background` must
  leave it hidden with a tray icon. The Run value must include `--background`.
- Add/remove excluded-folder rows and confirm immediate list updates, then reindex.
- Switch the GPU checkbox while a query is visible; the search worker must reload
  for the new device without restarting the application.
- Reindex twice quickly. Confirm cancellation/restart without two simultaneous
  writers, document counts rather than passage counts, and refreshed results.
- Confirm drive choices show the mount letter, volume label and total GB.
- Compare accent filename/Text spans, extension tiles, shortcut alignment and
  Meaning chips/underline with `docs/plan/launcher-mockup.html`.
- Test automatic software retry on a machine where femtovg creation fails; inspect
  launcher.log for both the failed startup and selected retry renderer.
