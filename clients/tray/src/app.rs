//! The Qt application object. It is a QApplication (Qt Widgets), so the QML
//! tray icon and its menu fall back to `QSystemTrayIcon` and `QMenu` where the
//! platform has no native ones (Windows menus, the offscreen self-test).
//! Hiding the popover (its last visible window) never quits the app; only
//! Quit does.

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qguiapplication.h");
        type QGuiApplication = cxx_qt_lib::QGuiApplication;

        include!("fallingfast-tray/src/app.h");
        /// The application, with the process's own arguments (Qt takes its
        /// own, such as `-platform`).
        #[namespace = "fallingfast"]
        #[cxx_name = "trayApplicationNew"]
        fn new_application(args: &Vec<String>) -> UniquePtr<QGuiApplication>;
        /// Puts `text` on the clipboard, and clears it after `clear_after_ms`
        /// (when above 0) if it still holds that text. GUI thread only.
        #[namespace = "fallingfast"]
        #[cxx_name = "copyToClipboard"]
        fn copy_to_clipboard(text: &QString, clear_after_ms: i32);
        /// The text on the clipboard, or nothing. GUI thread only.
        #[namespace = "fallingfast"]
        #[cxx_name = "clipboardText"]
        fn clipboard_text() -> QString;

        #[namespace = "fallingfast"]
        #[cxx_name = "documentsFolder"]
        fn documents_folder() -> QString;
        /// How far right the pointer is; NaN on Wayland. GUI thread only.
        #[namespace = "fallingfast"]
        #[cxx_name = "pointerX"]
        fn pointer_x() -> f64;
    }
}

pub use ffi::{copy_to_clipboard, new_application, pointer_x};

/// The clipboard for jobs on copied text (`ui::Clip`).
/// The person's Documents folder; empty without one.
pub fn documents() -> String {
    ffi::documents_folder().to_string()
}

pub fn clip(put: Option<String>) -> String {
    match put {
        Some(text) => {
            copy_to_clipboard(&ffi::QString::from(text.as_str()), 0);
            text
        }
        None => ffi::clipboard_text().to_string(),
    }
}
