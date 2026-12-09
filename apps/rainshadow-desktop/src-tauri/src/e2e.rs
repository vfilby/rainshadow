//! Debug-only driver for smoke-testing the real `.app` (WebDriver doesn't support WKWebView).
//!
//! Only in debug builds, and only with `RAINSHADOW_E2E_STDIN=1`: every stdin line is evaluated
//! as JavaScript in the main webview, and the page reports back with
//! `window.__TAURI_INTERNALS__.invoke("e2e_report", { text })`, printed to stdout as
//! `E2E <text>`. Release builds compile none of the driver; `e2e_report` exists but prints
//! nothing there. See apps/rainshadow-desktop/README.md "Smoke-testing the real app".

use tauri::AppHandle;

pub const ENV: &str = "RAINSHADOW_E2E_STDIN";

fn enabled() -> bool {
    cfg!(debug_assertions) && std::env::var_os(ENV).is_some()
}

/// Read JS lines from stdin and run them in the main webview.
pub fn maybe_spawn_stdin_driver(app: &AppHandle) {
    if !enabled() {
        return;
    }
    #[cfg(debug_assertions)]
    {
        use std::io::BufRead;
        use tauri::Manager;
        let app = app.clone();
        eprintln!("rainshadow: {ENV} set: evaluating stdin lines in the webview (debug build)");
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.eval(&line);
                }
            }
        });
    }
    #[cfg(not(debug_assertions))]
    let _ = app;
}

/// The page's side of the driver: print a result line.
#[tauri::command]
pub fn e2e_report(text: String) {
    if enabled() {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "E2E {}", text.replace('\n', "\\n"));
        let _ = out.flush();
    }
}
