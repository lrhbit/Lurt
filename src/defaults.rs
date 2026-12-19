//! Listing Lurt under "Open with" for web files, for the current user only.
//! It never makes itself the default: Windows leaves that choice to the user.

use windows::{
    Win32::{
        System::Registry::{
            HKEY_CURRENT_USER, REG_NONE, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
        },
        UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
    },
    core::HSTRING,
};

/// What opens web files.
const FILE_ID: &str = "LurtHTML";
/// File types, and which of the above opens each.
const FILES: [(&str, &str); 6] = [
    (".htm", FILE_ID),
    (".html", FILE_ID),
    (".shtml", FILE_ID),
    (".xhtml", FILE_ID),
    (".svg", FILE_ID),
    (".url", FILE_ID),
];
/// Raise when what `register` writes changes, so earlier registrations are rewritten.
const LAYOUT: &str = "3";

/// The Microsoft Store package declares all this in its manifest instead.
pub fn packaged() -> bool {
    std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(r"\WindowsApps\"))
}

fn read(key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Set a text value, creating the key if needed. The name "" is the key's default value.
fn write(key: &str, name: &str, value: &str) -> windows::core::Result<()> {
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * 2) as u32,
        )
    }
    .ok()
}

/// Whether Lurt is listed under "Open with" for web files.
pub fn registered() -> bool {
    read(&format!(r"Software\Classes\{FILE_ID}"), "").is_some()
}

/// List this copy of Lurt under "Open with" for web files.
pub fn register() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    write_keys(&exe.to_string_lossy()).map_err(|e| e.message())?;
    notify();
    Ok(())
}

fn write_keys(exe: &str) -> windows::core::Result<()> {
    let icon = format!("{exe},0");
    let open = format!("\"{exe}\" \"%1\"");
    let key = format!(r"Software\Classes\{FILE_ID}");
    write(&key, "", "Lurt Document")?;
    write(&format!(r"{key}\DefaultIcon"), "", &icon)?;
    write(&format!(r"{key}\shell\open\command"), "", &open)?;
    let app = format!(r"{key}\Application");
    write(&app, "ApplicationName", "Lurt")?;
    write(&app, "ApplicationIcon", &icon)?;
    for (ext, id) in FILES {
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(format!(r"Software\Classes\{ext}\OpenWithProgids")),
                &HSTRING::from(id),
                REG_NONE.0,
                None,
                0,
            )
        }
        .ok()?;
    }
    write(&key, "Layout", LAYOUT)?;
    Ok(())
}

/// Remove everything `register` wrote.
pub fn unregister() {
    unsafe {
        for (ext, id) in FILES {
            let key = HSTRING::from(format!(r"Software\Classes\{ext}\OpenWithProgids"));
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &HSTRING::from(id));
        }
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(format!("Software\\Classes\\{FILE_ID}")));
    }
    notify();
}

/// Keep an existing registration working. Lurt is a single file that can be moved: if
/// the registered copy is gone, point Windows at this one.
pub fn repair() {
    if packaged() || !registered() {
        return;
    }
    let Some(command) = read(&format!(r"Software\Classes\{FILE_ID}\shell\open\command"), "") else { return };
    let path = std::path::Path::new(command.trim_matches('"'));
    if !path.exists() {
        let _ = register();
    }
}

fn notify() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}
