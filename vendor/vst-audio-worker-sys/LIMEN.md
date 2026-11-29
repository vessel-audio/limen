# vst-audio-worker-sys, patched for limen

A copy of `vst-audio-worker-sys` 0.13.0 (upstream: https://github.com/115dkk/vst-audio,
under the licences in this directory) with two changes, selected by
`[patch.crates-io]` in the workspace `Cargo.toml` so that plain cargo and the
nix build both use it. The copy is not a workspace member (`exclude = ["vendor"]`),
so workspace tests, clippy and rustfmt leave it alone.

**The first change** (`src/vst3.rs`, `setProcessing(1)` on the audio path): a plugin
answering `kNotImplemented` is no longer a fault. The VST3 spec lets a plugin
leave `setProcessing` unimplemented, and hosts carry on. Upstream treats any
answer other than `kResultOk` as a failure and stops the worker on the first
audio block, so Kilohearts' Carve EQ could never process: its node was always
passed through.

Upstream's `main` (checked 2026-11-28, release 0.13.0) has the same check, and
no issue about it.

```diff
diff --git a/src/vst3.rs b/src/vst3.rs
index 97e8d95..a12c086 100644
--- a/src/vst3.rs
+++ b/src/vst3.rs
@@ -2005,7 +2005,10 @@ impl Vst3Processor {
             if !self.processing {
                 // SAFETY: sole audio handle, active configured component, entering processing.
                 let status = unsafe { self.shared.processor.setProcessing(1) };
-                if status != kResultOk {
+                // The VST3 spec lets a plugin leave setProcessing unimplemented, and
+                // hosts carry on without it (Kilohearts' Carve EQ answers
+                // kNotImplemented). Only a real refusal is a fault.
+                if status != kResultOk && status != kNotImplemented {
                     plugin_failed = Some(AudioFailure::SetProcessing(status));
                     return false;
                 }
```

**The second change** (`src/unix/editor_macos.rs`, `src/vst3.rs`,
`src/plugin.rs`; macOS): the worker keeps running AppKit with no editor open.
Upstream pumps AppKit only from an open editor's `pump()`, so once an editor is
dropped nothing runs the main run loop again. A window closed outside a pump,
as when the editor is dropped on a close request, is ordered out in AppKit but
never in the window server. It stays drawn on screen with nothing answering
it, its close button shown pressed (seen with Carve EQ, 2026-11-30). The event
loop of `EditorWindow::pump` is now the free function `pump_app`, which each
plugin's `idle` also calls whenever it has no editor.

```diff
--- a/src/vst3.rs
+++ b/src/vst3.rs
@@ impl Vst3Plugin { pub fn idle(&mut self)
         {
             self.editor = None;
             self.closed_editor = true;
         }
+        // limen: keep AppKit running with no editor open, so the closing of one
+        // reaches the window server instead of leaving its window on screen.
+        #[cfg(target_os = "macos")]
+        if self.editor.is_none() {
+            crate::editor::pump_app();
+        }
```

`src/plugin.rs` gets the same lines at the end of the VST2 plugin's `idle`, and
`src/unix/editor_macos.rs` moves the body of `EditorWindow::pump` into
`pub fn pump_app()`, which `pump` now calls before reading whether the window
closed.

Drop this directory and the `[patch.crates-io]` entry once a release has both
fixes, or when the VST3 host is replaced.
