# Windows-only desktop launcher that calls the search library in-process

The desktop app targets Microsoft Windows only, even though development happens on Linux and the CLI stays Linux-tested. It is a Slint launcher (winit backend, femtovg renderer with the software renderer as fallback) in its own workspace crate, and it links the kbach library directly instead of spawning the CLI's `serve` mode, so the search index and the embedding model stay resident in one process and the CLI does not pay the GUI's build cost.

## Considered Options

- Linux (Wayland/Hyprland) first: rejected, the people this is for use Windows.
- Talking to `kbach-rs serve` over stdin/stdout: rejected, two processes to ship and keep in step for no gain.
