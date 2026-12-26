use std::ffi::c_char;
use std::sync::OnceLock;

use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, ffi, msg_send, sel};
use tauri::AppHandle;

const TERMINATE_CANCEL: usize = 0;
const TERMINATE_NOW: usize = 1;

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Menu Quit, Cmd+Q and the Dock all call `terminate:`, which never reaches
/// Tauri's `ExitRequested`, and tao's delegate doesn't answer this question.
pub fn install(app: &AppHandle) {
    if APP.set(app.clone()).is_err() {
        return;
    }
    type ShouldTerminate = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize;
    let added = unsafe {
        let application: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![application, delegate];
        let Some(delegate) = delegate.as_ref() else {
            tracing::warn!("quit warning: the app has no delegate yet");
            return;
        };
        let class: *const AnyClass = delegate.class();
        let method = std::mem::transmute::<ShouldTerminate, Imp>(should_terminate);
        let types: *const c_char = c"Q@:@".as_ptr();
        ffi::class_addMethod(class.cast_mut(), sel!(applicationShouldTerminate:), method, types).as_bool()
    };
    if !added {
        tracing::warn!("quit warning: could not watch for quitting");
    }
}

extern "C-unwind" fn should_terminate(_delegate: *mut AnyObject, _command: Sel, _sender: *mut AnyObject) -> usize {
    let held = !system_is_ending() && APP.get().is_some_and(super::hold);
    if held {
        TERMINATE_CANCEL
    } else {
        TERMINATE_NOW
    }
}

fn system_is_ending() -> bool {
    let quit_reason = u32::from_be_bytes(*b"why?");
    unsafe {
        let manager: *mut AnyObject = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let event: *mut AnyObject = msg_send![manager, currentAppleEvent];
        if event.is_null() {
            return false;
        }
        let reason: *mut AnyObject = msg_send![event, attributeDescriptorForKeyword: quit_reason];
        !reason.is_null()
    }
}
