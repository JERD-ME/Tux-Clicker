# Security

Please don't open a public issue for a hole in the security. Report it with "Report a vulnerability" on the page [Security](https://github.com/JERD-ME/Tux-Clicker/security) of this project, which only its owner can read. Only the newest release gets fixes.

What is worth a close look:

- **The password:** `src/access.rs` asks for it through the system's own window (`pkexec`), which the app never sees. The commands that then run as root only let the user open `/dev/uinput`, the keyboards or the mice, and take that back at once.
- **The keyboards:** `src/keyboards.rs` reads them to look for the hotkey. No key is kept, written down or sent.
- **The mice:** `src/mice.rs` reads them only while the user has the clicks go with a mouse button. Nothing of that is kept, written down or sent.
- **The updates:** `src/updates.rs` and `src/renew.rs` only take a file of this project's releases on GitHub, over an encrypted connection, with the checksum that GitHub shows for it.
- **The door to the open window:** `src/instance.rs` is a socket in the user's own folder, for `--start`, `--stop`, `--toggle` and `--profile`.
