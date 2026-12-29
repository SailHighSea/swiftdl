//! macOS hands magnet links and .torrent files to a running app as an event,
//! not as arguments.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};

struct Ivars {
    opened: Box<dyn Fn(String)>,
}

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            for url in urls.iter() {
                let link = if url.isFileURL() { url.path() } else { url.absoluteString() };
                if let Some(link) = link {
                    (self.ivars().opened)(link.to_string());
                }
            }
        }
    }
);

/// Calls `opened` with each link or file path macOS asks SwiftDL to open. Call
/// it on the main thread, after the window system has started.
pub fn listen(opened: impl Fn(String) + 'static) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let this = Delegate::alloc(mtm).set_ivars(Ivars { opened: Box::new(opened) });
    // SAFETY: NSObject's plain initialiser.
    let this: Retained<Delegate> = unsafe { msg_send![super(this), init] };
    NSApplication::sharedApplication(mtm).setDelegate(Some(ProtocolObject::from_ref(&*this)));
    // The application holds its delegate weakly; this one lasts as long as it.
    std::mem::forget(this);
}
