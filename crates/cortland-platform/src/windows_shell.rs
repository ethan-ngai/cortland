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
