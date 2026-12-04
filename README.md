# SysDeck

A desktop app for editing and checking Linux system and desktop configuration safely, built with beginners in mind. Version 1 targets **NixOS + Hyprland**.

> **Early release.** SysDeck edits real configuration files. Keep your own backup of anything important before using it.

## Features

- **File explorer** to browse folders and open files in tabs
- **Text editor** with multiple tabs, search, find and replace, syntax highlighting, and unsaved-change indicators
- **Integrated terminal** panel that runs nothing until you use it
- **Backups** created before saving, with a list of previous versions and restore
- **Diff preview** to see what changed before you save, with saved and unsaved changes shown separately
- **Test Configuration** to validate your config without applying it
- **NixOS integration:** detects NixOS, finds flake and traditional configurations, runs validation and builds, lists system generations, and offers switch and rollback only after explicit confirmation
- **Hyprland integration:** finds your config files and recognizes keybindings, monitors, animations and window rules, and validates the configuration
- **Plain-language explanations** of settings, errors and risky operations

## Safety

- Nothing is applied, reloaded or switched automatically
- System-level actions require explicit confirmation and show the exact command
- Privileges are never raised silently
- Browsing a file never modifies or deletes it
- A passing Test Configuration does **not** guarantee your configuration works at runtime

## Install (NixOS)

Requires Nix with flakes enabled (`experimental-features = nix-command flakes`) on x86_64 Linux.

Run it once without installing:

```
nix run github:azadmolham24-wq/sysdeck
```

Install it to your profile, which also adds it to your app launcher:

```
nix profile install github:azadmolham24-wq/sysdeck
```

Log out and back in if it doesn't appear in the launcher right away.

## Build from source

```
git clone https://github.com/azadmolham24-wq/sysdeck.git
cd sysdeck
nix build
./result/bin/sysdeck
```

## Known limitations

- Only NixOS and Hyprland are supported
- Packaged for x86_64 Linux only
- Drag-and-drop into the workspace is not supported
- Editing root-owned files is not supported

## License

MIT. See [LICENSE](LICENSE).
