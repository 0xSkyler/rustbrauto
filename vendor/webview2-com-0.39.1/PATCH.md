# RustBrAuto compatibility patch

Base: webview2-com 0.39.1, upstream commit edc2caf886175ccaebe86078c9cfe1ae2a187328, MIT. All upstream APIs and bindings are preserved.

An optimized four-profile native run stalled indefinitely while opening a tab. The captured main-thread stack was inside Browser::open -> webview2_com::wait_with_pump -> GetMessageA. The same wait loop serves WebView2 environment/controller creation and cookie callbacks.

The patched wait dispatches STA COM calls and window messages using CoWaitForMultipleHandles, observes disconnected senders, and imposes a 30-second deadline. Its short sleeping waits allow the unchanged upstream channel senders to deliver results without a separate notification API. It does not bypass WebView2's security, threading ownership or website controls. Tests cover ready/disconnected channels, cross-thread delivery and timeout. The actual optimized four-session workflow is a separate native CI gate with an external process deadline.

References: https://learn.microsoft.com/en-us/windows/win32/api/combaseapi/nf-combaseapi-cowaitformultiplehandles ; https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/threading-model ; https://github.com/tauri-apps/wry/issues/1665 . The upstream issue is supporting context; the captured RustBrAuto stall and native regression are the project evidence.
