#![allow(unsafe_code)]

use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, IPersistFile, StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{
            FOLDERID_Programs, IShellLinkW, KF_FLAG_CREATE, PropertiesSystem::IPropertyStore,
            SHGetKnownFolderPath, ShellLink,
        },
    },
    core::{HSTRING, Interface, Result},
};

pub const APP_ID: &str = "io.github.ethan-ngai.cortland";

pub fn start_menu_programs() -> Result<PathBuf> {
    // SAFETY: The Shell returns a null-terminated COM allocation. Copy it before freeing it.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_CREATE, None)?;
        let directory = PathBuf::from(OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Ok(directory)
    }
}

pub fn write_start_menu_shortcut(executable: &Path, destination: &Path) -> Result<()> {
    let executable = HSTRING::from(executable.as_os_str());
    let destination = HSTRING::from(destination.as_os_str());
    // SAFETY: The caller runs before GUI startup. All COM references are released
    // on this thread before balancing the successful initialization.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&executable)?;
            link.SetIconLocation(&executable, 0)?;
            let store: IPropertyStore = link.cast()?;
            store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(APP_ID))?;
            store.Commit()?;
            let file: IPersistFile = link.cast()?;
            file.Save(&destination, true)
        })();
        CoUninitialize();
        result
    }
}

/// Opt-in, per-user installation. Leave other applications' handlers alone.
pub fn register_music_links(executable: &Path) -> std::io::Result<()> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let (classes, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(r"Software\Classes")?;
    install_protocol(&classes, executable)
}

fn install_protocol(classes: &winreg::RegKey, executable: &Path) -> std::io::Result<()> {
    use winreg::enums::REG_OPENED_EXISTING_KEY;
    let (scheme, disposition) = classes.create_subkey("cortland")?;
    if matches!(disposition, REG_OPENED_EXISTING_KEY)
        && scheme
            .get_value::<String, _>("CortlandOwner")
            .as_deref()
            .ok()
            != Some(APP_ID)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Another application owns this protocol",
        ));
    }
    scheme.set_value("CortlandOwner", &APP_ID)?;
    scheme.set_value("", &"URL:Cortland Music")?;
    let mut command = OsString::from("\"");
    command.push(executable);
    command.push("\" \"%1\"");
    scheme
        .create_subkey(r"shell\open\command")?
        .0
        .set_value("", &command)?;
    scheme.set_value("URL Protocol", &"")
}

#[cfg(test)]
mod protocol_tests {
    use super::*;
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    #[test]
    fn protocol_preserves_other_handlers_and_quotes_both_arguments() -> std::io::Result<()> {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let temp = tempfile::tempdir()?;
        let key = Path::new(r"Software\CortlandTests").join(temp.path().file_name().unwrap());
        let (classes, _) = root.create_subkey(&key)?;
        let executable = Path::new(r"C:\Program Files\Cortland\music.exe");
        install_protocol(&classes, executable)?;
        install_protocol(&classes, executable)?;
        let command: String = classes
            .open_subkey(r"cortland\shell\open\command")?
            .get_value("")?;
        assert_eq!(command, r#""C:\Program Files\Cortland\music.exe" "%1""#);
        classes
            .create_subkey("cortland")?
            .0
            .delete_value("CortlandOwner")?;
        assert_eq!(
            install_protocol(&classes, executable).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        root.delete_subkey_all(key)
    }
}
