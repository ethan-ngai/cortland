//! Core Audio route hints. Actual format support still depends on the renderer.
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectPropertyAddress,
    kAudioDevicePropertyPreferredChannelLayout, kAudioDevicePropertyTransportType,
    kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBluetoothLE,
    kAudioDeviceTransportTypeBuiltIn, kAudioDeviceTransportTypeUSB,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeOutput,
    kAudioObjectSystemObject, kAudioObjectUnknown,
};
use objc2_core_audio_types::{
    kAudioChannelLayoutTag_UseChannelBitmap, kAudioChannelLayoutTag_UseChannelDescriptions,
};
use objc2_core_foundation::{CFRetained, CFString};
use std::ptr::{self, NonNull};

/// The storage must match the selected property's ABI. Only the returned byte
/// count is populated, since channel layouts have variable-length tails.
unsafe fn read<T>(object: u32, selector: u32, scope: u32, storage: &mut T) -> Option<usize> {
    let address = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut size = size_of::<T>().try_into().ok()?;
    // SAFETY: The caller supplies aligned storage for this property and Core
    // Audio receives its exact capacity. No pointers escape this synchronous call.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(storage).cast(),
        )
    };
    (status == 0 && size as usize <= size_of::<T>()).then_some(size as usize)
}

fn channels([tag, bitmap, count]: [u32; 3]) -> u32 {
    if tag == kAudioChannelLayoutTag_UseChannelDescriptions {
        count
    } else if tag == kAudioChannelLayoutTag_UseChannelBitmap {
        bitmap.count_ones()
    } else {
        tag & 0xffff
    }
}

fn stereo_route(transport: u32, name: &str) -> bool {
    if transport == kAudioDeviceTransportTypeBuiltIn {
        name.contains("MacBook") || name.contains("iMac")
    } else if transport == kAudioDeviceTransportTypeUSB {
        name.contains("Studio Display")
    } else {
        (transport == kAudioDeviceTransportTypeBluetooth
            || transport == kAudioDeviceTransportTypeBluetoothLE)
            && (name.contains("AirPods") || name.contains("Beats"))
    }
}

pub fn spatial_route() -> bool {
    if !objc2::available!(macos = 12.0) {
        return false;
    }
    let global = kAudioObjectPropertyScopeGlobal;
    let mut device = kAudioObjectUnknown;
    let mut transport = 0_u32;
    let mut name = ptr::null_mut::<CFString>();
    // SAFETY: Device and transport are UInt32. The preferred channel layout
    // starts with three UInt32 fields. Ignore its variable-length descriptions.
    // Core Audio transfers one retained CFString for the device name.
    unsafe {
        if read(
            kAudioObjectSystemObject as u32,
            kAudioHardwarePropertyDefaultOutputDevice,
            global,
            &mut device,
        ) != Some(4)
            || device == kAudioObjectUnknown
        {
            return false;
        }
        let mut layout = [0_u32; 1024];
        if read(
            device,
            kAudioDevicePropertyPreferredChannelLayout,
            kAudioObjectPropertyScopeOutput,
            &mut layout,
        )
        .is_some_and(|size| size >= 12)
            && channels([layout[0], layout[1], layout[2]]) > 2
        {
            return true;
        }
        if read(
            device,
            kAudioDevicePropertyTransportType,
            global,
            &mut transport,
        ) != Some(4)
            || read(device, kAudioObjectPropertyName, global, &mut name) != Some(size_of_val(&name))
        {
            return false;
        }
        NonNull::new(name).is_some_and(|ptr| {
            let name = CFRetained::from_raw(ptr);
            stereo_route(transport, &name.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channel_counts_respect_all_three_core_audio_layout_encodings() {
        assert_eq!(
            channels([kAudioChannelLayoutTag_UseChannelDescriptions, 0, 6]),
            6
        );
        assert_eq!(
            channels([kAudioChannelLayoutTag_UseChannelBitmap, 0b1011, 0]),
            3
        );
        assert_eq!(channels([(101 << 16) | 2, 0, 8]), 2);
    }

    #[test]
    fn stereo_devices_must_match_the_transport() {
        assert!(stereo_route(
            kAudioDeviceTransportTypeBluetoothLE,
            "AirPods Pro"
        ));
        assert!(stereo_route(
            kAudioDeviceTransportTypeBuiltIn,
            "MacBook Pro Speakers"
        ));
        assert!(!stereo_route(kAudioDeviceTransportTypeUSB, "AirPods Pro"));
        assert!(!stereo_route(
            kAudioDeviceTransportTypeBluetooth,
            "Headphones"
        ));
    }
}
