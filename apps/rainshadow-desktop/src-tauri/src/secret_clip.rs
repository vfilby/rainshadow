//! Copying secrets (invite links) to the macOS clipboard.
//!
//! An invite link is a bearer secret: anyone holding it can ask to join. So it is written
//! with the nspasteboard.org `org.nspasteboard.ConcealedType` marker (clipboard managers
//! and history tools skip such items), and cleared after [`CLEAR_AFTER`] if the clipboard
//! still holds it. "Still holds it" is decided by the pasteboard's change count, so we never
//! need to read the clipboard (and never clear something the user copied since).

use std::time::Duration;

/// How long an invite link stays on the clipboard.
pub const CLEAR_AFTER: Duration = Duration::from_secs(120);

#[cfg(target_os = "macos")]
mod mac {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;

    pub const CONCEALED: &str = "org.nspasteboard.ConcealedType";

    /// Write `text` as a concealed string. Returns the change count to compare later.
    pub fn copy_concealed(pb: &NSPasteboard, text: &str) -> Option<isize> {
        pb.clearContents();
        // SAFETY: an immutable AppKit constant, valid for the life of the process.
        let string_type = unsafe { NSPasteboardTypeString };
        if !pb.setString_forType(&NSString::from_str(text), string_type) {
            return None;
        }
        pb.setString_forType(&NSString::from_str(""), &NSString::from_str(CONCEALED));
        Some(pb.changeCount())
    }

    /// Clear the pasteboard if nothing was copied since `count`. True if it cleared.
    pub fn clear_if_unchanged(pb: &NSPasteboard, count: isize) -> bool {
        if pb.changeCount() != count {
            return false;
        }
        pb.clearContents();
        true
    }

    pub fn general() -> objc2::rc::Retained<NSPasteboard> {
        NSPasteboard::generalPasteboard()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // A private, uniquely named pasteboard: never the user's clipboard.
        fn scratch() -> objc2::rc::Retained<NSPasteboard> {
            NSPasteboard::pasteboardWithUniqueName()
        }

        fn read(pb: &NSPasteboard, ty: &str) -> Option<String> {
            pb.stringForType(&NSString::from_str(ty)).map(|s| s.to_string())
        }

        #[test]
        fn concealed_and_cleared_only_if_unchanged() {
            let pb = scratch();
            let string_type = unsafe { NSPasteboardTypeString }.to_string();
            let count = copy_concealed(&pb, "rainshadow://h/join?v=2&s=secret").unwrap();
            assert_eq!(read(&pb, &string_type).as_deref(), Some("rainshadow://h/join?v=2&s=secret"));
            assert!(read(&pb, CONCEALED).is_some(), "marked concealed");
            assert!(clear_if_unchanged(&pb, count));
            assert_eq!(read(&pb, &string_type), None, "cleared");

            // The user copied something else in the meantime: leave it alone.
            let count = copy_concealed(&pb, "rainshadow://h/join?v=2&s=other").unwrap();
            pb.clearContents();
            pb.setString_forType(&NSString::from_str("my own text"), unsafe { NSPasteboardTypeString });
            assert!(!clear_if_unchanged(&pb, count));
            assert_eq!(read(&pb, &string_type).as_deref(), Some("my own text"));
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::{clear_if_unchanged, copy_concealed, general};
