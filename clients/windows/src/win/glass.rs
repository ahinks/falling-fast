//! The system's "show animations" setting, for the tray app's glass.

use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::BOOL;

/// "Show animations in Windows" is off: the app keeps still.
pub fn reduce_motion() -> bool {
    let mut on = BOOL::from(true);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to `on`.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut on as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && !on.as_bool()
}
