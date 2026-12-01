# Multi-session integration notes

Each running session owns a separate Browser (WebContext/WebView2 environment with a dedicated profile directory) and Runner. The active session occupies the native live preview. Inactive sessions continue through their own bounded event channels. Switching the preview swaps ownership without recreating profile or execution state. Idle sessions may be unloaded under the resident limit, preserving profile data and safe last URL. Interrupted runs retain their write-ahead checkpoints and require review.

Configured session count, resident browser limit, workflow concurrency and aggregate memory budget are independent. 1–100 configurations are allowed; rendering all 100 is conditional on actual available memory. No renderer is started just to populate a decorative dashboard card.
