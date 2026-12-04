# Third-party notices

Forge's own code is proprietary. Rust crates it depends on keep their own licences, which `cargo deny check licenses` enforces (`deny.toml`). This file lists third-party binaries that end up inside the Forge executable and are not covered by a crate's licence.

## Microsoft WebView2 loader (Windows only)

- File: `WebView2LoaderStatic.lib` (x64, x86 and arm64), from the Microsoft Edge WebView2 SDK.
- How it gets in: the `webview2-com-sys` crate (0.39.1, MIT) ships the SDK's loader libraries and links `WebView2LoaderStatic.lib` statically into `forge.exe`, through `wry`. Forge does not ship `WebView2Loader.dll`.
- Copyright: Microsoft Corporation.
- Licence: the Microsoft Edge WebView2 SDK licence, https://aka.ms/webview2/license (also included in the `Microsoft.Web.WebView2` NuGet package as `LICENSE.txt`). Keep its copyright notice and conditions with any Forge release that includes the Windows build.
- The WebView2 Runtime itself is not shipped with Forge. It is part of Windows, or the user installs it from Microsoft.
