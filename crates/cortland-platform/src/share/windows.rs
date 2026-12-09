#![allow(unsafe_code)]

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager},
    Foundation::{TypedEventHandler, Uri},
    Win32::{
        Foundation::HWND,
        System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
        UI::Shell::IDataTransferManagerInterop,
    },
    core::{HSTRING, Result, factory},
};

#[derive(Default)]
pub struct ShareSheet {
    request: Option<ShareRequest>,
    apartment: Option<Apartment>,
}

impl ShareSheet {
    pub fn show(&mut self, link: &str, title: &str, _: (f64, f64), window: &impl HasWindowHandle) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(handle.hwnd.get() as *mut _);
        if let Err(error) = self.show_for_window(link, title, hwnd) {
            eprintln!("Cortland could not open Windows Share: {error}");
        }
    }

    fn show_for_window(&mut self, link: &str, title: &str, hwnd: HWND) -> Result<()> {
        if self.apartment.is_none() {
            // SAFETY: The UI thread owns this apartment until the share sheet is dropped.
            unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
            self.apartment = Some(Apartment(PhantomData));
        }
        self.request = None;
        let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
        // SAFETY: The caller keeps the live HWND borrowed for this call.
        let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
        let title = HSTRING::from(title);
        let link = HSTRING::from(link);
        let token = manager.DataRequested(&TypedEventHandler::<
            DataTransferManager,
            DataRequestedEventArgs,
        >::new(move |_, args| {
            let data = args.ok()?.Request()?.Data()?;
            data.Properties()?.SetTitle(&title)?;
            data.SetWebLink(&Uri::CreateUri(&link)?)
        }))?;
        let request = ShareRequest { manager, token };
        // SAFETY: The HWND remains borrowed and its data handler is registered.
        unsafe { interop.ShowShareUIForWindow(hwnd)? };
        self.request = Some(request);
        Ok(())
    }
}

struct ShareRequest {
    manager: DataTransferManager,
    token: i64,
}

impl Drop for ShareRequest {
    fn drop(&mut self) {
        let _ = self.manager.RemoveDataRequested(self.token);
    }
}

struct Apartment(PhantomData<Rc<()>>);

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Each Apartment balances one successful RoInitialize on this thread.
        unsafe { RoUninitialize() };
    }
}
