//! What a helper gives up before it opens anything: a file that takes hold of a program can do no more than that
//! program may.

/// From now on, and for good, this process only reads and computes: it reaches no network, writes nowhere, starts no
/// program and has none that runs act for it. `false` where Crowler does not know how to (all but macOS so far), or when
/// the system refuses; then it goes on as before.
pub fn shut_in() -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{CStr, c_char, c_int};
        unsafe extern "C" {
            // what browsers shut their pages in with; there is no newer way for a program without a bundle of its own
            fn sandbox_init(rules: *const c_char, flags: u64, wrong: *mut *mut c_char) -> c_int;
            fn sandbox_free_error(wrong: *mut c_char);
        }
        // everything the system's own readers need stays allowed, since it differs from one macOS to the next
        const RULES: &CStr = c"(version 1)
            (allow default)
            (deny network*)
            (deny file-write*)
            (allow file-write-data (literal \"/dev/null\"))
            (deny file-read* (regex #\"/Library/Keychains/\"))
            (deny process-exec*)
            (deny process-fork)
            (deny signal (target others))
            (deny lsopen)
            (deny appleevent-send)
            (deny job-creation)
            (deny mach-register)
            (deny mach-lookup
                (global-name \"com.apple.SecurityServer\")
                (global-name \"com.apple.securityd.xpc\")
                (global-name \"com.apple.nsurlsessiond\")
                (global-name \"com.apple.dnssd.service\")
                (global-name \"com.apple.pasteboard.1\")
                (global-name \"com.apple.coreservices.launchservicesd\")
                (global-name \"com.apple.coreservices.appleevents\"))";
        let mut wrong = std::ptr::null_mut();
        // SAFETY: the rules end with a zero, and what is said to be wrong is given back
        unsafe {
            let done = sandbox_init(RULES.as_ptr(), 0, &mut wrong) == 0;
            if !wrong.is_null() {
                sandbox_free_error(wrong);
            }
            done
        }
    }
    #[cfg(not(target_os = "macos"))]
    false
}
