//! What only an iPhone or iPad needs. The app goes back to iOS 12, the last
//! system for the first iPads with 64 bits, so nothing newer is used here.

use anyhow::{Context as _, Result, ensure};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::fs::File;
use std::path::PathBuf;

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    fn NSSetUncaughtExceptionHandler(handler: Option<unsafe extern "C" fn(*mut AnyObject)>);
}

/// A part of a text, as the system wants to have it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Range {
    location: isize,
    length: isize,
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontCreateForString(
        font: *const c_void,
        text: *const c_void,
        part: Range,
    ) -> *const c_void;
}

/// The system has this since iOS 13. `fontique` calls it for letters that the
/// fonts of the app lack, and iOS 12 would end the app. The linker takes this one
/// instead, which finds a font for the letters without looking at the language.
///
/// # Safety
/// As for the function of the system with the same name.
#[unsafe(no_mangle)]
unsafe extern "C" fn CTFontCreateForStringWithLanguage(
    font: *const c_void,
    text: *const c_void,
    part: Range,
    _language: *const c_void,
) -> *const c_void {
    // SAFETY: the caller promises the same for this one.
    unsafe { CTFontCreateForString(font, text, part) }
}

/// Everything before the window opens.
pub fn prepare() -> Result<()> {
    let home = PathBuf::from(std::env::var_os("HOME").context("no folder for the app")?);
    // A cable and iTunes are enough to read this folder, see `Info.plist`.
    let result = keep_log(&home.join("Documents"));
    // The listener does not see this one, and iOS keeps it for the app.
    let data = home.join("Library/Application Support/Sonzeira");
    std::fs::create_dir_all(&data)?;
    // SAFETY: called once at startup before any other threads are spawned.
    unsafe { std::env::set_var("ESOUND_DATA_DIR", &data) };
    result
}

/// Without a Mac, nobody can look into the app while it runs. The file says
/// what happened, and the one of the last start is kept next to it.
fn keep_log(folder: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join("sonzeira.log");
    let _ = std::fs::rename(&path, folder.join("sonzeira-anterior.log"));
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        .target(env_logger::Target::Pipe(Box::new(File::create(&path)?)))
        .try_init()?;
    std::panic::set_hook(Box::new(|info| {
        let trace = std::backtrace::Backtrace::force_capture();
        log::error!("{info}\n{trace}");
    }));
    // SAFETY: the handler has the type that the system wants.
    unsafe { NSSetUncaughtExceptionHandler(Some(last_words)) };
    let version = crate::updater::VERSION;
    log::info!("Sonzeira {version} on iOS {}", system_version());
    Ok(())
}

/// The system ends the app after this, such as when it lacks a method that a
/// library has called.
unsafe extern "C" fn last_words(exception: *mut AnyObject) {
    // SAFETY: the system passes an `NSException`, which has both.
    let (name, reason) = unsafe {
        let name: Option<Retained<NSString>> = msg_send![exception, name];
        let reason: Option<Retained<NSString>> = msg_send![exception, reason];
        (name, reason)
    };
    let say = |text: Option<Retained<NSString>>| text.map(|text| text.to_string());
    log::error!("{:?}: {:?}", say(name), say(reason));
}

fn system_version() -> String {
    // SAFETY: both methods are there since iOS 2, and return objects.
    unsafe {
        let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
        let version: Retained<NSString> = msg_send![&*info, operatingSystemVersionString];
        version.to_string()
    }
}

/// Tell the system that this app plays music. It then goes on with the screen
/// off, and also when the switch at the side silences other sounds.
pub fn take_the_speaker() -> Result<()> {
    let category = NSString::from_str("AVAudioSessionCategoryPlayback");
    // SAFETY: a null pointer means that nobody wants to know more about an
    // error. The category has the text of the constant with the same name.
    let (is_set, is_active): (bool, bool) = unsafe {
        let nothing = std::ptr::null_mut::<*mut AnyObject>();
        let session: Retained<AnyObject> = msg_send![class!(AVAudioSession), sharedInstance];
        (
            msg_send![&*session, setCategory: &*category, error: nothing],
            msg_send![&*session, setActive: true, error: nothing],
        )
    };
    ensure!(is_set && is_active, "iOS gives no sound to the app");
    Ok(())
}
