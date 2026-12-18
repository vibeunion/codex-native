# Codex Native Windows repaint backport

- Base: published Apache-2.0 crate `gpui-fast-windows 0.1.23`; the license and upstream notices are retained.
- Fix: Apache-2.0 backport of [RSCode PR #1088](https://github.com/rokartur/rscode/pull/1088), head `6925a64ae6815b5fe75796a5e7c7b337b9cdc7c7`, in `src/events.rs`, `src/fast/frame_schedule.rs`, `src/fast/minimize_restore.rs`, `src/platform.rs`, and `src/window.rs`.
- When an early frame is parked while the native window is hidden, showing or restoring the window explicitly wakes the frame worker. A transition back to a presentable state redraws once. Requests while hidden still coalesce; no periodic redraw timer is added.
- Remove the Cargo override when a compatible upstream release contains this behavior and passes the Windows startup test below.

On Windows x64, run the scheduler tests with `cargo test --locked -p gpui-fast-windows --lib fast::frame_schedule::tests`. On the affected Windows 11 machine, launch the installed OEM shortcut and, without moving or resizing the window, verify that Settings opens and keyboard input displays. Repeat after minimize/restore and maximize/restore, then check that a window left idle does not redraw continuously. Test with default rendering options, not the DirectComposition workaround.
